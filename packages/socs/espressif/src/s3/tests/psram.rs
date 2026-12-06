//! Whole-chip tests for 8 MB octal DDR PSRAM over SPI0/SPI1 CS1, MMU bit 15 data-bus mapping,
//! DCache timing and sync, code run from PSRAM through the ICache, GDMA sending from PSRAM,
//! chunk/rewind invariance, and loud refusals for ungated or unmodeled paths (instruction-bus
//! stores to PSRAM, ECC, and non-octal modes).

use super::*;

const SPI0: u32 = 0x6000_3000;
const SPI1: u32 = 0x6000_2000;
const EXTMEM: u32 = 0x600c_4000;
const SYSCON: u32 = 0x6002_6000;

const SPI_MEM_CMD: u32 = 0x00;
const SPI_MEM_ADDR: u32 = 0x04;
const SPI_MEM_CTRL: u32 = 0x08;
const SPI_MEM_USER: u32 = 0x18;
const SPI_MEM_USER1: u32 = 0x1c;
const SPI_MEM_USER2: u32 = 0x20;
const SPI_MEM_MOSI_DLEN: u32 = 0x24;
const SPI_MEM_MISO_DLEN: u32 = 0x28;
const SPI_MEM_MISC: u32 = 0x34;
const SPI_MEM_CACHE_SCTRL: u32 = crate::s3::psram::SPI0_CACHE_SCTRL;
const SPI_MEM_SRAM_CLK: u32 = crate::s3::psram::SPI0_SRAM_CLK;
const SPI_MEM_W0: u32 = 0x58;
const SPI_MEM_SPI_SMEM_TIMING_CALI: u32 = crate::s3::psram::SPI0_SMEM_TIMING_CALI;
const SPI_MEM_SPI_SMEM_DIN_MODE: u32 = crate::s3::psram::SPI0_SMEM_DIN_MODE;
const SPI_MEM_SPI_SMEM_DIN_NUM: u32 = crate::s3::psram::SPI0_SMEM_DIN_NUM;
const SPI_MEM_SPI_SMEM_AC: u32 = crate::s3::psram::SPI0_SMEM_AC;
const SPI_MEM_DDR: u32 = 0xe0;
const SPI_MEM_SPI_SMEM_DDR: u32 = 0xe4;
const SPI_MEM_CORE_CLK_SEL: u32 = crate::s3::psram::SPI0_CORE_CLK_SEL;

const EXTMEM_DCACHE_CTRL: u32 = EXTMEM + crate::s3::psram::EXTMEM_DCACHE_CTRL;
const EXTMEM_DCACHE_SYNC_CTRL: u32 = EXTMEM + crate::s3::psram::EXTMEM_DCACHE_SYNC_CTRL;
const EXTMEM_DCACHE_SYNC_ADDR: u32 = EXTMEM + crate::s3::psram::EXTMEM_DCACHE_SYNC_ADDR;
const EXTMEM_DCACHE_SYNC_SIZE: u32 = EXTMEM + crate::s3::psram::EXTMEM_DCACHE_SYNC_SIZE;
const EXTMEM_ICACHE_CTRL: u32 = EXTMEM + crate::s3::icache::EXTMEM_ICACHE_CTRL;
const EXTMEM_ICACHE_SYNC_CTRL: u32 = EXTMEM + crate::s3::icache::EXTMEM_ICACHE_SYNC_CTRL;
const EXTMEM_ICACHE_SYNC_ADDR: u32 = EXTMEM + crate::s3::icache::EXTMEM_ICACHE_SYNC_ADDR;
const EXTMEM_ICACHE_SYNC_SIZE: u32 = EXTMEM + crate::s3::icache::EXTMEM_ICACHE_SYNC_SIZE;
const MMU_TABLE: u32 = 0x600c_5000;

const SYSCON_SRAM_ACE0_ATTR: u32 = SYSCON + 0x5c;

const DATA_SRAM: u32 = 0x3fcb_0000;

/// 24-bit `RSR at, CCOUNT` (`op0=0, t=at, sr=234 (0xea), op1=3, op2=0`).
pub(super) fn rsr_ccount(t: u8) -> [u8; 3] {
    [t << 4, 234, 0x03]
}

/// 24-bit `L8UI at, as, imm8` (`op0=2, r=0, s=as, t=at, imm8`).
fn l8ui(t: u8, s: u8, offset: u8) -> [u8; 3] {
    [t << 4 | 2, s, offset]
}

/// 24-bit `L16UI at, as, imm8*2` (`op0=2, r=1, s=as, t=at, imm8`).
fn l16ui(t: u8, s: u8, offset_halfs: u8) -> [u8; 3] {
    [t << 4 | 2, 0x10 | s, offset_halfs]
}

/// 24-bit `S8I at, as, imm8` (`op0=2, r=4, s=as, t=at, imm8`).
fn s8i(t: u8, s: u8, offset: u8) -> [u8; 3] {
    [t << 4 | 2, 0x40 | s, offset]
}

/// 24-bit `S16I at, as, imm8*2` (`op0=2, r=5, s=as, t=at, imm8`).
fn s16i(t: u8, s: u8, offset_halfs: u8) -> [u8; 3] {
    [t << 4 | 2, 0x50 | s, offset_halfs]
}

/// 24-bit `L32AI at, as, imm8*4` (`op0=2, r=0xb, s=as, t=at, imm8`).
fn l32ai(t: u8, s: u8, offset_words: u8) -> [u8; 3] {
    [t << 4 | 2, 0xb0 | s, offset_words]
}

/// 24-bit `S32RI at, as, imm8*4` (`op0=2, r=0xf, s=as, t=at, imm8`).
fn s32ri(t: u8, s: u8, offset_words: u8) -> [u8; 3] {
    [t << 4 | 2, 0xf0 | s, offset_words]
}

/// 24-bit `NOP` (`0x0020f0`).
const NOP24: [u8; 3] = [0xf0, 0x20, 0x00];

/// Runs `cycles` `NOP`s from internal SRAM, long enough for every SPI0 transfer queued before
/// them to finish, so the next PSRAM miss starts on an idle bus.
fn idle(p: &mut Program, cycles: usize) {
    for _ in 0..cycles {
        p.raw(&NOP24);
    }
}

/// At orbe's own tuning point (`TIMING_CALI` 0xb, 240 MHz CPU, 80 MHz octal DDR PSRAM), word
/// `w` of a 32-byte line fill reaches the core this many cycles after the fill starts.
const fn word_ready(w: u32) -> u32 {
    82 + 6 * w
}
/// The same line's fill keeps SPI0 busy this long.
const FILL: u32 = 123;
/// A dirty victim's writeback keeps SPI0 busy this long, ahead of the fill.
const WRITEBACK: u32 = 100;

/// 24-bit `CALLX0 as` (`op0=0, n=0, m=3, s=as, r=0, op1=0, op2=0`).
pub(super) fn callx0(s: u8) -> [u8; 3] {
    [0xc0, s, 0x00]
}

/// `movi a2, imm` then `ret`, as two little-endian words, the second padded with zeros.
fn returns(imm: u8) -> [u32; 2] {
    [u32::from_le_bytes([0x22, 0xa0, imm, 0x80]), 0]
}

/// Attaches a 64 KB blank flash, seeds the SPI0/EXTMEM/SYSCON registers that flash boot leaves
/// present, maps the given MMU slots, optionally enables 8 MB octal PSRAM, and disables the
/// flashboot watchdog.
pub(super) fn setup_chip(chip: Esp32s3, with_psram: bool, mmu_entries: &[(u32, u32)]) -> Esp32s3 {
    setup_chip_with_flash(chip, vec![0xff; 0x1_0000], with_psram, mmu_entries)
}

/// [`setup_chip`] with `flash` as the flash's bytes.
fn setup_chip_with_flash(
    mut chip: Esp32s3,
    flash: Vec<u8>,
    with_psram: bool,
    mmu_entries: &[(u32, u32)],
) -> Esp32s3 {
    let mut flash = Flash::new(flash.into());
    for &(slot, entry) in mmu_entries {
        flash.write_mmu(slot * 4, entry);
    }
    chip.soc.attach_flash(flash);
    for addr in [
        SPI0 + SPI_MEM_CACHE_SCTRL,
        SPI0 + SPI_MEM_SRAM_CLK,
        SPI0 + SPI_MEM_SPI_SMEM_TIMING_CALI,
        SPI0 + SPI_MEM_SPI_SMEM_DIN_MODE,
        SPI0 + SPI_MEM_SPI_SMEM_DIN_NUM,
        SPI0 + SPI_MEM_SPI_SMEM_AC,
        SPI0 + SPI_MEM_SPI_SMEM_DDR,
        SPI0 + SPI_MEM_CORE_CLK_SEL,
        EXTMEM_DCACHE_CTRL,
        EXTMEM_DCACHE_SYNC_CTRL,
        EXTMEM_DCACHE_SYNC_ADDR,
        EXTMEM_DCACHE_SYNC_SIZE,
        EXTMEM_ICACHE_CTRL,
        EXTMEM_ICACHE_SYNC_CTRL,
        EXTMEM_ICACHE_SYNC_ADDR,
        EXTMEM_ICACHE_SYNC_SIZE,
        SYSCON_SRAM_ACE0_ATTR,
    ] {
        chip.soc.restore(addr, 0);
    }
    if with_psram {
        chip.use_psram(PsramKind::Octal8Mb);
    }
    chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
    chip
}

/// Appends an octal DDR SPI1 CS1 user command to `pairs`.
#[allow(clippy::too_many_arguments)]
fn push_spi1_octal_cmd(
    pairs: &mut Vec<(u32, u32)>,
    cmd: u16,
    addr: u32,
    dummy_cycles: u32,
    write_word: Option<u32>,
    read_bits: u32,
    write_bits: u32,
) {
    // SPI_MEM_CTRL: FCMD_OCT (9) | FADDR_OCT (6) | FDIN_OCT (5) | FDOUT_OCT (4).
    let ctrl = (1 << 9) | (1 << 6) | (1 << 5) | (1 << 4);
    // SPI_MEM_DDR: FMEM_DDR_EN (bit 0).
    let ddr = 1 << 0;
    // SPI_MEM_MISC: CS0_DIS (1<<0), CS1 selected (bit 1 clear).
    let misc = 1 << 0;
    let mut user = (1 << 31) | (1 << 30); // USR_COMMAND | USR_ADDR
    if dummy_cycles > 0 {
        user |= 1 << 29;
    }
    if read_bits > 0 {
        user |= 1 << 28;
    }
    if write_bits > 0 {
        user |= 1 << 27;
    }
    // 32-bit address ((32 - 1) << 26) + dummy_cyclelen.
    let user1 = (31 << 26) | dummy_cycles.saturating_sub(1);
    // 16-bit command ((16 - 1) << 28) | cmd.
    let user2 = (15 << 28) | u32::from(cmd);

    pairs.push((SPI1 + SPI_MEM_CTRL, ctrl));
    pairs.push((SPI1 + SPI_MEM_DDR, ddr));
    pairs.push((SPI1 + SPI_MEM_MISC, misc));
    pairs.push((SPI1 + SPI_MEM_ADDR, addr));
    pairs.push((SPI1 + SPI_MEM_USER, user));
    pairs.push((SPI1 + SPI_MEM_USER1, user1));
    pairs.push((SPI1 + SPI_MEM_USER2, user2));
    if let Some(word) = write_word {
        pairs.push((SPI1 + SPI_MEM_W0, word));
    }
    if write_bits > 0 {
        pairs.push((SPI1 + SPI_MEM_MOSI_DLEN, write_bits - 1));
    }
    if read_bits > 0 {
        pairs.push((SPI1 + SPI_MEM_MISO_DLEN, read_bits - 1));
    }
    // Trigger USR command (bit 18).
    pairs.push((SPI1 + SPI_MEM_CMD, 1 << 18));
}

/// Programs SPI0 to ESP-IDF's 80 MHz octal DDR PSRAM configuration and switches CPU to 240 MHz.
fn push_idf_80m_psram_regs(pairs: &mut Vec<(u32, u32)>) {
    // SYSTEM_SYSCLK_CONF_REG = PLL (1 << 10), SYSTEM_CPU_PER_CONF_REG = 240 MHz (2 | 1<<2).
    pairs.push((SYSTEM + 0x60, 1 << 10));
    pairs.push((SYSTEM + 0x10, 0x6));
    // SPI0 80 MHz Octal DDR (matching ESP-IDF v5.5.5 esp_psram_impl_octal.c).
    pairs.push((SPI0 + SPI_MEM_CORE_CLK_SEL, 0x0000_0002));
    pairs.push((SPI0 + SPI_MEM_SRAM_CLK, 0x0001_0001));
    pairs.push((SPI0 + SPI_MEM_CACHE_SCTRL, 0x01f7_c479));
    pairs.push((SPI0 + SPI_MEM_SPI_SMEM_AC, 0x0400_b18f));
    pairs.push((SPI0 + SPI_MEM_SPI_SMEM_TIMING_CALI, 0x0000_000b));
    pairs.push((SPI0 + SPI_MEM_SPI_SMEM_DDR, 0x0000_3023));
    // DCache enabled: 32 KB, 4-way, 32 B line (EXTMEM_DCACHE_CTRL = 0x0000_0009).
    pairs.push((EXTMEM_DCACHE_CTRL, 0x0000_0009));
}

#[test]
fn spi1_cs1_octal_ddr_mode_registers_direct_rw_and_timing_eye() {
    // 1. Update MR0/MR4/MR8, write and read back via SPI1 CS1 sync commands.
    let mut pairs = Vec::new();
    push_spi1_octal_cmd(&mut pairs, 0xc0c0, 0, 0, Some(0x0000_0039), 0, 16);
    push_spi1_octal_cmd(&mut pairs, 0xc0c0, 4, 0, Some(0x0000_0040), 0, 16);
    push_spi1_octal_cmd(&mut pairs, 0xc0c0, 8, 0, Some(0x0000_0003), 0, 16);
    push_spi1_octal_cmd(&mut pairs, 0x8080, 0x0010_0000, 6, Some(0xcafe_babe), 0, 32);
    // Program IDF's 160 MHz core clock + default eye point {4, 0, extra_dummy=2} (dummy = 21).
    pairs.push((SPI0 + SPI_MEM_CORE_CLK_SEL, 0x0000_0002));
    pairs.push((SPI0 + SPI_MEM_SPI_SMEM_DIN_MODE, 4));
    pairs.push((SPI0 + SPI_MEM_SPI_SMEM_DIN_NUM, 0));
    pairs.push((SPI0 + SPI_MEM_SPI_SMEM_TIMING_CALI, 0x0000_000b));
    push_spi1_octal_cmd(&mut pairs, 0x0000, 0x0010_0000, 21, None, 32, 0);

    let mut chip = setup_chip(stores(&pairs).chip(), true, &[]);
    assert_eq!(chip.run_until(c(4000)), None);
    assert_eq!(chip.unmodeled().count(), 0);
    assert_eq!(chip.load_word(SPI1 + SPI_MEM_W0), Ok(0xcafe_babe));

    // 2. Read MR2 (density 64 Mbit + KGD good die 0x5d) via 0x4040.
    let mut mr_pairs = vec![
        (SPI0 + SPI_MEM_CORE_CLK_SEL, 0x0000_0002),
        (SPI0 + SPI_MEM_SPI_SMEM_DIN_MODE, 4),
        (SPI0 + SPI_MEM_SPI_SMEM_DIN_NUM, 0),
        (SPI0 + SPI_MEM_SPI_SMEM_TIMING_CALI, 0x0000_000b),
    ];
    push_spi1_octal_cmd(&mut mr_pairs, 0x4040, 2, 21, None, 16, 0);
    let mut mr_chip = setup_chip(stores(&mr_pairs).chip(), true, &[]);
    assert_eq!(mr_chip.run_until(c(2000)), None);
    let mr2 = mr_chip.load_word(SPI1 + SPI_MEM_W0).unwrap() & 0xff;
    // APS6408L-3OBM-BA MR2 = 0x8b: bit 7 Good-Die=1 (Pass), bits 4:3 Dev ID=1, bits 2:0 Density=3 (64 Mbit).
    assert_eq!(mr2, 0x8b, "MR2 good die + 64 Mbit density");

    // 3. Sweep IDF's 160 MHz / 80 MHz DTR PSRAM delay table
    // (`MSPI_TIMING_PSRAM_CONFIG_TABLE_CORE_CLK_160M_MODULE_CLK_80M_DTR_MODE`) and verify
    // indices 4, 5, 6 pass (consecutive length 3, midpoint index 5 = {4, 0, 2}).
    const IDF_80M_TABLE: [(u32, u32, u32); 10] = [
        (0, 0, 0),
        (4, 2, 2),
        (1, 2, 1),
        (4, 1, 2),
        (1, 0, 1),
        (4, 0, 2),
        (0, 0, 1),
        (4, 2, 3),
        (1, 2, 2),
        (4, 1, 3),
    ];
    let mut passing = Vec::new();
    for (idx, &(din_mode, din_num, extra_dummy)) in IDF_80M_TABLE.iter().enumerate() {
        let mut sweep = Vec::new();
        push_spi1_octal_cmd(&mut sweep, 0x8080, 0x0000_0000, 6, Some(0x1357_9bdf), 0, 32);
        sweep.push((SPI0 + SPI_MEM_CORE_CLK_SEL, 0x0000_0002));
        sweep.push((SPI0 + SPI_MEM_SPI_SMEM_DIN_MODE, din_mode));
        sweep.push((SPI0 + SPI_MEM_SPI_SMEM_DIN_NUM, din_num));
        let cali = if extra_dummy > 0 {
            (extra_dummy << 2) | 0x3
        } else {
            0x1
        };
        sweep.push((SPI0 + SPI_MEM_SPI_SMEM_TIMING_CALI, cali));
        push_spi1_octal_cmd(
            &mut sweep,
            0x0000,
            0x0000_0000,
            18 + extra_dummy,
            None,
            32,
            0,
        );
        let mut sweep_chip = setup_chip(stores(&sweep).chip(), true, &[]);
        assert_eq!(sweep_chip.run_until(c(2000)), None);
        if sweep_chip.load_word(SPI1 + SPI_MEM_W0) == Ok(0x1357_9bdf) {
            passing.push(idx);
        }
    }
    assert_eq!(passing, vec![4, 5, 6], "80 MHz PSRAM tuning eye");
}

#[test]
fn mmu_bit15_data_bus_rw_dcache_hit_miss_eviction_and_sync_cycles() {
    // Configure 240 MHz + 80 MHz Octal DDR PSRAM + 32 KB 4-way 32 B DCache (256 sets, stride 8 KB),
    // then:
    //  1. Cold load at 0x3c00_0000 -> miss, waits for word 0 (+80 cycles)
    //  2. Warm load at 0x3c00_0004 (same 32 B line) -> hit, but word 1 lands 6 cycles after
    //     word 0, one cycle after this load asks (+1 cycle)
    //  3. Invalidate 1 cache block (32 B) at 0x3c00_0000 -> next load misses (+80 cycles)
    //  4. Store 4 dirty lines in set 0 (stride 8192 B across 0x3c00_0000..0x3c00_6000), then
    //     load 5th line in set 0 (0x3c00_8000) -> the oldest line, dirty, is written back
    //     before the fill (+100 + 80 = +180 cycles)
    //  5. Byte and word stores/loads on page 1 (0x3c01_0000) work properly.
    let mut setup_pairs = Vec::new();
    push_idf_80m_psram_regs(&mut setup_pairs);

    let mut literals: Vec<u32> = setup_pairs.iter().flat_map(|&(a, v)| [a, v]).collect();
    let base_idx = literals.len();
    literals.extend([
        0x3c00_0000,             // +0: psram page 0
        EXTMEM_DCACHE_SYNC_ADDR, // +1
        EXTMEM_DCACHE_SYNC_SIZE, // +2
        EXTMEM_DCACHE_SYNC_CTRL, // +3
        1,                       // +4: sync size = 1 cache block (32 B)
        1 << 0,                  // +5: EXTMEM_DCACHE_INVALIDATE_ENA
        DATA_SRAM,               // +6: results buffer in internal SRAM
        0x3c00_2000,             // +7..+10: set 0 ways 1..3 and way 4 (evict trigger)
        0x3c00_4000,
        0x3c00_6000,
        0x3c00_8000,
        0x3c01_0000, // +11: psram page 1
        0xdead_beef, // +12: test word
    ]);

    let mut program = Program::new(&literals);
    for k in 0..setup_pairs.len() {
        program.l32r(2, 2 * k).l32r(3, 2 * k + 1).rri8(6, 3, 2, 0);
    }
    program.l32r(6, base_idx + 6); // a6 = DATA_SRAM
    program.l32r(2, base_idx); // a2 = 0x3c00_0000

    // Sample 1: cold load at 0x3c00_0000 -> [DATA_SRAM + 0] = t0, [DATA_SRAM + 4] = t1
    program
        .raw(&rsr_ccount(4))
        .rri8(2, 3, 2, 0) // l32i a3, a2, 0 (cold miss)
        .raw(&rsr_ccount(5))
        .rri8(6, 4, 6, 0)
        .rri8(6, 5, 6, 4);

    // Sample 2: warm load at 0x3c00_0004 (same 32 B cache line) -> [DATA_SRAM + 8..12]
    program
        .raw(&rsr_ccount(4))
        .rri8(2, 3, 2, 4) // l32i a3, a2, 4 (hit)
        .raw(&rsr_ccount(5))
        .rri8(6, 4, 6, 8)
        .rri8(6, 5, 6, 12);

    // Invalidate 1 cache block (32 B) at 0x3c00_0000 via EXTMEM_DCACHE_SYNC_CTRL, after the
    // first fill has left SPI0.
    idle(&mut program, 150);
    program
        .l32r(7, base_idx + 1)
        .rri8(6, 2, 7, 0) // SYNC_ADDR = 0x3c00_0000
        .l32r(7, base_idx + 2)
        .l32r(8, base_idx + 4)
        .rri8(6, 8, 7, 0) // SYNC_SIZE = 1 block
        .l32r(7, base_idx + 3)
        .l32r(8, base_idx + 5)
        .rri8(6, 8, 7, 0); // SYNC_CTRL = INVALIDATE_ENA

    // Sample 3: load at 0x3c00_0000 after invalidate -> miss again -> [DATA_SRAM + 16..20]
    program
        .raw(&rsr_ccount(4))
        .rri8(2, 3, 2, 0) // l32i a3, a2, 0 (miss after invalidate)
        .raw(&rsr_ccount(5))
        .rri8(6, 4, 6, 16)
        .rri8(6, 5, 6, 20);

    // Dirty all 4 ways of set 0 (0x3c00_0000 .. 0x3c00_6000, stride 8 KB).
    program.l32r(9, base_idx + 12); // a9 = 0xdead_beef
    program.rri8(6, 9, 2, 0); // s32i at 0x3c00_0000 (hit -> dirty)
    for way in 1..4 {
        program.l32r(7, base_idx + 6 + way).rri8(6, 9, 7, 0);
    }

    // Sample 4: load 5th address in set 0 (0x3c00_8000) -> dirty eviction + fill -> [DATA_SRAM + 24..28]
    idle(&mut program, 150);
    program
        .l32r(7, base_idx + 10) // 0x3c00_8000
        .raw(&rsr_ccount(4))
        .rri8(2, 3, 7, 0) // l32i a3, a7, 0 (dirty eviction + fill)
        .raw(&rsr_ccount(5))
        .rri8(6, 4, 6, 24)
        .rri8(6, 5, 6, 28);

    // Store and reload byte/word on page 1 (0x3c01_0000) -> [DATA_SRAM + 32].
    program
        .l32r(7, base_idx + 11) // 0x3c01_0000
        .rri8(6, 9, 7, 0) // s32i 0xdead_beef
        .raw(&s8i(8, 7, 1)) // s8i a8 (=1) at +1 -> 0xdead_01ef
        .rri8(2, 3, 7, 0) // l32i back
        .rri8(6, 3, 6, 32)
        .raw(&LOOP);

    let mut chip = setup_chip(program.chip(), true, &[(0, 0x8000), (1, 0x8001)]);
    assert_eq!(chip.run_until(c(3000)), None);
    assert_eq!(chip.unmodeled().count(), 0);

    let delta = |chip: &mut Esp32s3, slot: u32| -> u32 {
        let t0 = chip.load_word(DATA_SRAM + slot * 8).unwrap();
        let t1 = chip.load_word(DATA_SRAM + slot * 8 + 4).unwrap();
        t1.wrapping_sub(t0)
    };
    let cold_miss = delta(&mut chip, 0);
    let warm_hit = delta(&mut chip, 1);
    let after_inv_miss = delta(&mut chip, 2);
    let dirty_evict = delta(&mut chip, 3);

    // `rsr` + `l32i` take 2 cycles; every wait is on top of them.
    let hit = 2;
    // Word 1 lands one cycle after the warm load asks for it.
    assert_eq!(warm_hit, hit + 1, "DCache hit on a word still arriving");
    assert_eq!(cold_miss - hit, word_ready(0), "cold miss wait cycles");
    assert_eq!(after_inv_miss, cold_miss, "invalidate restores miss cost");
    assert_eq!(
        dirty_evict - hit,
        WRITEBACK + word_ready(0),
        "dirty eviction wait cycles"
    );
    // Page 1 word + byte overwrite verified.
    assert_eq!(chip.load_word(DATA_SRAM + 32), Ok(0xdead_01ef));
}

#[test]
fn psram_execution_is_chunk_and_rewind_invariant() {
    let mut setup_pairs = Vec::new();
    push_idf_80m_psram_regs(&mut setup_pairs);
    let mut literals: Vec<u32> = setup_pairs.iter().flat_map(|&(a, v)| [a, v]).collect();
    let base = literals.len();
    literals.extend([
        0x3c00_0000,
        0x3c00_1000,
        0x3c00_2000,
        0x1122_3344,
        DATA_SRAM,
    ]);
    let mut program = Program::new(&literals);
    for k in 0..setup_pairs.len() {
        program.l32r(2, 2 * k).l32r(3, 2 * k + 1).rri8(6, 3, 2, 0);
    }
    program
        .l32r(2, base)
        .l32r(3, base + 1)
        .l32r(4, base + 2)
        .l32r(5, base + 3)
        .l32r(6, base + 4)
        .rri8(6, 5, 2, 0) // store to line 0 (miss)
        .rri8(6, 5, 3, 0) // store to line 1 (miss)
        .rri8(2, 7, 2, 0) // hit
        .rri8(2, 8, 4, 0) // miss
        .raw(&rsr_ccount(9))
        .rri8(6, 7, 6, 0)
        .rri8(6, 9, 6, 4)
        .raw(&LOOP);

    let make = || setup_chip(program.chip(), true, &[(0, 0x8000)]);

    let mut whole = make();
    assert_eq!(whole.run_until(c(1000)), None);
    let whole_val = whole.load_word(DATA_SRAM).unwrap();
    let whole_cyc = whole.load_word(DATA_SRAM + 4).unwrap();
    assert_eq!(whole_val, 0x1122_3344);

    // Split execution at various step sizes must match whole-run CCOUNT and memory exactly.
    for step in [1, 7, 31] {
        let mut split = make();
        let mut t = 0;
        while t < 1000 {
            t = (t + step).min(1000);
            assert_eq!(split.run_until(c(t)), None, "step {step}");
        }
        assert_eq!(
            split.load_word(DATA_SRAM).unwrap(),
            whole_val,
            "step {step}"
        );
        assert_eq!(
            split.load_word(DATA_SRAM + 4).unwrap(),
            whole_cyc,
            "step {step}"
        );
    }

    // Rewind via clone/copy_from mid-run must reproduce the exact final state.
    let mut live = make();
    assert_eq!(live.run_until(c(120)), None);
    let snapshot = live.clone();
    assert_eq!(live.run_until(c(1000)), None);
    let first_cyc = live.load_word(DATA_SRAM + 4).unwrap();
    live.copy_from(&snapshot);
    assert_eq!(live.run_until(c(1000)), None);
    assert_eq!(live.load_word(DATA_SRAM + 4).unwrap(), first_cyc);
    assert_eq!(live.load_word(DATA_SRAM).unwrap(), whole_val);
}

#[test]
fn ungated_psram_is_refused_as_on_main() {
    // 1. Without `use_psram`, SPI1 CS1 user command refuses with FlashRefusal::Cs.
    let mut pairs = Vec::new();
    push_spi1_octal_cmd(&mut pairs, 0x4040, 0, 6, None, 16, 0);
    let mut chip = setup_chip(stores(&pairs).chip(), false, &[]);
    let halt = chip.run_until(c(2000));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(_, Fault::FlashCommand(FlashRefusal::Cs(_), _)))
        ),
        "ungated SPI1 CS1: got {halt:?}"
    );

    // 2. Without `use_psram`, MMU bit 15 data load refuses with Fault::UnmappedLoad.
    let mut load = Program::new(&[0x3c00_0000]);
    load.l32r(2, 0).rri8(2, 3, 2, 0).raw(&LOOP);
    let mut chip = setup_chip(load.chip(), false, &[(0, 0x8000)]);
    let halt = chip.run_until(c(200));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::UnmappedLoad {
                    address: 0x3c00_0000,
                    ..
                }
            ))
        ),
        "ungated MMU bit 15: got {halt:?}"
    );
}

#[test]
fn unmodeled_psram_paths_refuse_loudly() {
    // 1. Storing through the IROM window mapped to PSRAM refuses loudly. (Fetching and loading
    //    through it run through the ICache; see `code_runs_from_psram_through_the_icache`.)
    let mut istore = Program::new(&[0x4200_0000]);
    istore.l32r(2, 0).rri8(6, 3, 2, 0).raw(&LOOP);
    let mut chip = setup_chip(istore.chip(), true, &[(0, 0x8000)]);
    let halt = chip.run_until(c(200));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::Refused(Refused::Register("EXTMEM", "psram_ibus"), _)
            ))
        ),
        "IROM PSRAM store: got {halt:?}"
    );

    // 3. GDMA reading PSRAM runs; see `gdma_sends_a_psram_buffer_from_the_array_not_the_cache`.

    // 4. SYSCON PSRAM ECC enable refuses loudly.
    let ecc_pairs = vec![(SYSCON_SRAM_ACE0_ATTR, 1 << 8)];
    let mut chip = setup_chip(stores(&ecc_pairs).chip(), true, &[]);
    let halt = chip.run_until(c(200));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::Refused(Refused::Register("SYSCON", "psram_ecc"), _)
            ))
        ),
        "PSRAM ECC enable: got {halt:?}"
    );

    // 5. SPI0 QIO/DIO PSRAM mode (non-octal) refuses loudly on first PSRAM load.
    let mut qio = Program::new(&[SPI0 + SPI_MEM_CACHE_SCTRL, 1 << 2, 0x3c00_0000]);
    qio.l32r(2, 0)
        .l32r(3, 1)
        .rri8(6, 3, 2, 0)
        .l32r(4, 2)
        .rri8(2, 5, 4, 0)
        .raw(&LOOP);
    let mut chip = setup_chip(qio.chip(), true, &[(0, 0x8000)]);
    let halt = chip.run_until(c(200));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::Refused(Refused::Register("SPI0", "psram_mode"), _)
            ))
        ),
        "SPI0 non-octal PSRAM mode: got {halt:?}"
    );

    // 6. SPI1 non-octal CS1 command refuses loudly.
    let non_octal = vec![
        (SPI1 + SPI_MEM_MISC, 1 << 0), // CS1
        (SPI1 + SPI_MEM_DDR, 0),
        (SPI1 + SPI_MEM_CTRL, 0),
        (SPI1 + SPI_MEM_USER, 1 << 31),
        (SPI1 + SPI_MEM_USER2, (7 << 28) | 0x9f),
        (SPI1 + SPI_MEM_CMD, 1 << 18),
    ];
    let mut chip = setup_chip(stores(&non_octal).chip(), true, &[]);
    let halt = chip.run_until(c(200));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::Refused(Refused::Register("SPI1", "psram_mode"), _)
            ))
        ),
        "SPI1 non-octal CS1: got {halt:?}"
    );

    // 7. SPI1 unknown octal DDR CS1 command refuses loudly.
    let mut bad_cmd = Vec::new();
    push_spi1_octal_cmd(&mut bad_cmd, 0x2020, 0, 6, None, 16, 0);
    let mut chip = setup_chip(stores(&bad_cmd).chip(), true, &[]);
    let halt = chip.run_until(c(400));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::Refused(Refused::Register("SPI1", "psram_command"), _)
            ))
        ),
        "SPI1 unknown CS1 cmd: got {halt:?}"
    );
}

/// Starts a program that switches to 240 MHz + 80 MHz octal DDR PSRAM + 32 KB 4-way 32 B DCache
/// and returns `(program, base_index_of_extra_literals)`.
fn begin_psram_program(extra: &[u32]) -> (Program, usize) {
    let mut setup_pairs = Vec::new();
    push_idf_80m_psram_regs(&mut setup_pairs);
    let mut literals: Vec<u32> = setup_pairs.iter().flat_map(|&(a, v)| [a, v]).collect();
    let base = literals.len();
    literals.extend_from_slice(extra);
    let mut p = Program::new(&literals);
    for k in 0..setup_pairs.len() {
        p.l32r(2, 2 * k).l32r(3, 2 * k + 1).rri8(6, 3, 2, 0);
    }
    (p, base)
}

#[test]
fn dcache_sync_writeback_invalidate_clean_and_eviction_data_coherence() {
    // Exercises ESP32-S3 TRM v1.8 §3.3.3.3 data coherence through the full CPU + EXTMEM path:
    //  1. Store X, WRITEBACK + INVALIDATE -> reload sees X.
    //  2. Store Y, INVALIDATE only -> dirty line is discarded; reload sees X.
    //  3. Store Z, CLEAN only -> line stays valid (hit sees Z, 0 wait cycles), then evicting it
    //     costs the fill's first word only, no 100-cycle writeback, and reloading sees X.
    //  4. Single-block INVALIDATE (SYNC_SIZE = 1) at line 0 leaves dirty line 1 (+32 B) intact.
    //  5. Evict 16 dirty lines through a single 4-way set and reload all 16 intact.
    let mut extra = vec![
        DATA_SRAM,               // +0
        0x3c00_0000,             // +1: target line 0 (phys 0)
        EXTMEM_DCACHE_SYNC_ADDR, // +2
        EXTMEM_DCACHE_SYNC_SIZE, // +3
        EXTMEM_DCACHE_SYNC_CTRL, // +4
        0x1111_1111,             // +5: X
        0x2222_2222,             // +6: Y
        0x3333_3333,             // +7: Z
        0x5555_5555,             // +8: neighbor line 1 dirty value
        0x3c00_2000,             // +9..+12: 4 other lines in set 0 (evict target line 0)
        0x3c00_4000,
        0x3c00_6000,
        0x3c00_8000,
    ];
    let evict_base = extra.len();
    for i in 0..16u32 {
        // 16 lines in set 1 (offset +0x20), stride 8 KB across pages 1..3.
        extra.push(0x3c01_0020 + i * 0x2000);
    }

    let (mut p, b) = begin_psram_program(&extra);
    p.l32r(6, b); // a6 = DATA_SRAM
    p.l32r(2, b + 1); // a2 = 0x3c00_0000

    // 1. Store X, WRITEBACK (bit 1) then INVALIDATE (bit 0) 1 block -> reload -> [DATA_SRAM + 0].
    p.l32r(3, b + 5).rri8(6, 3, 2, 0);
    p.l32r(7, b + 2).rri8(6, 2, 7, 0); // SYNC_ADDR = 0x3c00_0000
    p.l32r(7, b + 3).movi(8, 1).rri8(6, 8, 7, 0); // SYNC_SIZE = 1 block (32 B)
    p.l32r(7, b + 4).movi(8, 2).rri8(6, 8, 7, 0); // WRITEBACK
    p.movi(8, 1).rri8(6, 8, 7, 0); // INVALIDATE
    p.rri8(2, 4, 2, 0).rri8(6, 4, 6, 0);

    // 2. Store Y (dirty), INVALIDATE only (no writeback) -> reload -> [DATA_SRAM + 4] (must be X).
    p.l32r(3, b + 6).rri8(6, 3, 2, 0);
    p.movi(8, 1).rri8(6, 8, 7, 0); // INVALIDATE only
    p.rri8(2, 4, 2, 0).rri8(6, 4, 6, 4);

    // 3. Store Z (dirty), CLEAN (bit 2) -> load hits (0 wait, returns Z) -> [DATA_SRAM + 8..16].
    p.l32r(3, b + 7).rri8(6, 3, 2, 0);
    p.movi(8, 4).rri8(6, 8, 7, 0); // CLEAN only
    p.raw(&rsr_ccount(9))
        .rri8(2, 4, 2, 0) // hit returning Z
        .raw(&rsr_ccount(10))
        .rri8(6, 4, 6, 8)
        .rri8(6, 9, 6, 12)
        .rri8(6, 10, 6, 16);

    // Evict the CLEANed line by loading 4 other lines in set 0; the 4th load evicts 0x3c00_0000
    // cleanly (no writeback cost) -> measure 4th load in [DATA_SRAM + 20..24].
    for k in 0..3 {
        p.l32r(3, b + 9 + k).rri8(2, 4, 3, 0);
    }
    idle(&mut p, 150);
    p.l32r(3, b + 12)
        .raw(&rsr_ccount(9))
        .rri8(2, 4, 3, 0)
        .raw(&rsr_ccount(10))
        .rri8(6, 9, 6, 20)
        .rri8(6, 10, 6, 24);
    // Reload 0x3c00_0000 after clean eviction -> [DATA_SRAM + 28] (must be X, not Z).
    p.rri8(2, 4, 2, 0).rri8(6, 4, 6, 28);

    // 4. Range sync isolation: dirty line 1 (+32 B), invalidate 1 block at line 0 -> line 1 stays
    //    intact and cached -> [DATA_SRAM + 32..40].
    p.l32r(3, b + 8).rri8(6, 3, 2, 32); // s32i 0x5555_5555 at 0x3c00_0020
    p.movi(8, 1).rri8(6, 8, 7, 0); // INVALIDATE 1 block at 0x3c00_0000
    p.raw(&rsr_ccount(9))
        .rri8(2, 4, 2, 32)
        .raw(&rsr_ccount(10))
        .rri8(6, 4, 6, 32)
        .rri8(6, 9, 6, 36)
        .rri8(6, 10, 6, 40);

    // 5. Dirty eviction chain: store 1..=16 into 16 lines all in set 1, then reload all 16
    //    into [DATA_SRAM + 44..108].
    for i in 0..16usize {
        p.l32r(3, b + evict_base + i)
            .movi(4, (i + 1) as u8)
            .rri8(6, 4, 3, 0);
    }
    for i in 0..16usize {
        p.l32r(3, b + evict_base + i)
            .rri8(2, 4, 3, 0)
            .rri8(6, 4, 6, 44 + 4 * i as u8);
    }
    p.raw(&LOOP);

    let mut chip = setup_chip(
        p.chip(),
        true,
        &[(0, 0x8000), (1, 0x8001), (2, 0x8002), (3, 0x8003)],
    );
    assert_eq!(chip.run_until(c(12_000)), None);
    let w = |chip: &mut Esp32s3, off: u32| chip.load_word(DATA_SRAM + off).unwrap();

    assert_eq!(w(&mut chip, 0), 0x1111_1111, "after WRITEBACK + INVALIDATE");
    assert_eq!(
        w(&mut chip, 4),
        0x1111_1111,
        "INVALIDATE without WRITEBACK discards dirty Y"
    );
    assert_eq!(
        w(&mut chip, 8),
        0x3333_3333,
        "CLEAN keeps line valid with Z"
    );
    assert_eq!(
        w(&mut chip, 16).wrapping_sub(w(&mut chip, 12)),
        2,
        "hit after CLEAN costs 0 wait cycles"
    );
    assert_eq!(
        w(&mut chip, 24).wrapping_sub(w(&mut chip, 20)) - 2,
        word_ready(0),
        "evicting CLEANed line skips writeback (fill only)"
    );
    assert_eq!(
        w(&mut chip, 28),
        0x1111_1111,
        "CLEAN cleared dirty without writing Z back to PSRAM"
    );
    assert_eq!(
        w(&mut chip, 32),
        0x5555_5555,
        "single-block invalidate leaves adjacent dirty line untouched"
    );
    assert_eq!(
        w(&mut chip, 40).wrapping_sub(w(&mut chip, 36)),
        2,
        "adjacent line stays a DCache hit"
    );
    let reloaded: Vec<u32> = (0..16).map(|i| w(&mut chip, 44 + 4 * i)).collect();
    assert_eq!(reloaded, (1..=16).collect::<Vec<u32>>());
}

#[test]
fn dcache_geometry_tracks_extmem_dcache_ctrl_reg() {
    // Verify SIZE_MODE (64 KB vs 32 KB) and BLOCKSIZE_MODE (64 B vs 32 B) from
    // EXTMEM_DCACHE_CTRL_REG.
    let (mut p, b) = begin_psram_program(&[
        DATA_SRAM,          // +0
        EXTMEM_DCACHE_CTRL, // +1
        0x0000_000d,        // +2: enable (1) | SIZE_MODE=64KB (1<<2) | BLOCKSIZE=32B (1<<3)
        0x0000_0011,        // +3: enable (1) | SIZE_MODE=32KB (0) | BLOCKSIZE=64B (2<<3)
        0x3c00_0000,        // +4
        0x3c00_2000,        // +5: same set as +4 at 32 KB, different set at 64 KB
        0x3c00_4000,        // +6: same set as +4 at 64 KB (512 sets * 32 B = 16 KB stride)
        0x3c00_8000,        // +7
        0x3c00_c000,        // +8
    ]);
    p.l32r(6, b); // a6 = DATA_SRAM
    // Switch to 64 KB, 4-way, 32 B lines (512 sets, stride 16 KB = 0x4000).
    p.l32r(7, b + 1).l32r(8, b + 2).rri8(6, 8, 7, 0);
    // Load 4 lines at stride 16 KB plus 0x3c00_2000 (different set in 64 KB mode).
    for k in 4..=8 {
        p.l32r(2, b + k).rri8(2, 3, 2, 0);
    }
    // 0x3c00_0000 must still hit (only 4 ways used in set 0; 0x3c00_2000 went to set 256).
    p.l32r(2, b + 4)
        .raw(&rsr_ccount(4))
        .rri8(2, 3, 2, 0)
        .raw(&rsr_ccount(5))
        .rri8(6, 4, 6, 0)
        .rri8(6, 5, 6, 4);

    // Switch to 32 KB, 4-way, 64 B lines (BLOCKSIZE_MODE = 2).
    p.l32r(7, b + 1).l32r(8, b + 3).rri8(6, 8, 7, 0);
    // Cold load of the last word of the 64 B line at 0x3c00_0000, word 15, which only a 64 B
    // line has -> [DATA_SRAM + 8..12].
    idle(&mut p, 150);
    p.l32r(2, b + 4)
        .raw(&rsr_ccount(4))
        .rri8(2, 3, 2, 60)
        .raw(&rsr_ccount(5))
        .rri8(6, 4, 6, 8)
        .rri8(6, 5, 6, 12);
    // Load at +32 B (0x3c00_0020), word 8, hits the same 64 B line, which has arrived by
    // then -> [DATA_SRAM + 16..20].
    p.raw(&rsr_ccount(4))
        .rri8(2, 3, 2, 32)
        .raw(&rsr_ccount(5))
        .rri8(6, 4, 6, 16)
        .rri8(6, 5, 6, 20)
        .raw(&LOOP);

    let mut chip = setup_chip(p.chip(), true, &[(0, 0x8000)]);
    assert_eq!(chip.run_until(c(5000)), None);
    let delta = |chip: &mut Esp32s3, slot: u32| {
        let t0 = chip.load_word(DATA_SRAM + slot * 8).unwrap();
        let t1 = chip.load_word(DATA_SRAM + slot * 8 + 4).unwrap();
        t1.wrapping_sub(t0)
    };
    assert_eq!(
        delta(&mut chip, 0),
        2,
        "64 KB 4-way keeps all 4 ways + set 256"
    );
    // Each word of a line takes 2 SPI clocks, 6 CPU cycles, so word 15 of a 64 B line arrives
    // 90 cycles after word 0.
    assert_eq!(
        delta(&mut chip, 1) - 2,
        word_ready(15),
        "64 B cold line, last word wait cycles"
    );
    assert_eq!(delta(&mut chip, 2), 2, "+32 B hits within the 64 B line");
}

#[test]
fn exact_miss_cost_on_every_core_op_path_and_no_wait_leak() {
    let ops: [(&str, [u8; 3], u32, u32); 9] = [
        (
            "l32i",
            [3 << 4 | 2, 0x20 | 2, 0],
            0x3c00_0000,
            word_ready(0),
        ),
        ("l8ui", l8ui(3, 2, 0), 0x3c00_0020, word_ready(0)),
        ("l16ui", l16ui(3, 2, 0), 0x3c00_0040, word_ready(0)),
        (
            "s32i",
            [3 << 4 | 2, 0x60 | 2, 0],
            0x3c00_0060,
            word_ready(0),
        ),
        ("s8i", s8i(3, 2, 0), 0x3c00_0080, word_ready(0)),
        ("s16i", s16i(3, 2, 0), 0x3c00_00a0, word_ready(0)),
        ("l32ai", l32ai(3, 2, 0), 0x3c00_00c0, word_ready(0)),
        ("s32ri", s32ri(3, 2, 0), 0x3c00_00e0, word_ready(0)),
        (
            "unaligned l32i across two cold lines",
            [3 << 4 | 2, 0x20 | 2, 0],
            0x3c00_011e,
            // Word 7 of the first line, then word 0 of the second, whose fill starts once the
            // first line's word 7 has arrived and SPI0 has finished the first.
            FILL.max(word_ready(7)) + word_ready(0),
        ),
    ];

    for (name, op, addr, expected_wait) in ops {
        let (mut p, b) = begin_psram_program(&[addr, DATA_SRAM]);
        p.l32r(2, b)
            .l32r(6, b + 1)
            .movi(3, 0x42)
            .raw(&rsr_ccount(4))
            .raw(&op)
            .raw(&rsr_ccount(5))
            .raw(&NOP24)
            .raw(&rsr_ccount(7))
            .rri8(6, 4, 6, 0)
            .rri8(6, 5, 6, 4)
            .rri8(6, 7, 6, 8)
            .raw(&LOOP);

        let make = || setup_chip(p.chip(), true, &[(0, 0x8000)]);
        let mut whole = make();
        assert_eq!(whole.run_until(c(1200)), None, "{name}");
        let t0 = whole.load_word(DATA_SRAM).unwrap();
        let t1 = whole.load_word(DATA_SRAM + 4).unwrap();
        let t2 = whole.load_word(DATA_SRAM + 8).unwrap();
        let op_delta = t1.wrapping_sub(t0);
        let nop_delta = t2.wrapping_sub(t1);
        assert_eq!(op_delta, 2 + expected_wait, "{name} miss cost");
        assert_eq!(nop_delta, 2, "{name} leaked wait into following nop");

        for step in [1, 7] {
            let mut split = make();
            let mut t = 0;
            while t < 1200 {
                t = (t + step).min(1200);
                assert_eq!(split.run_until(c(t)), None, "{name} step {step}");
            }
            assert_eq!(
                split
                    .load_word(DATA_SRAM + 4)
                    .unwrap()
                    .wrapping_sub(split.load_word(DATA_SRAM).unwrap()),
                op_delta,
                "{name} step {step}"
            );
        }
    }
}

#[test]
fn data_edges_across_mmu_pages_4kb_pages_cache_lines_and_last_byte() {
    // Slot 0 -> phys 5, Slot 1 -> phys 2, Slot 2 -> phys 10, Slot 3 -> phys 5 (alias),
    // Slot 4 -> phys 127 (last 64 KB of 8 MB), Slot 5 -> phys 2 (alias).
    let mmu = [
        (0, 0x8005),
        (1, 0x8002),
        (2, 0x800a),
        (3, 0x8005),
        (4, 0x807f),
        (5, 0x8002),
    ];
    let (mut p, b) = begin_psram_program(&[
        DATA_SRAM,   // +0
        0x3c00_fffe, // +1: straddles slot 0 (phys 5) and slot 1 (phys 2)
        0x1234_5678, // +2
        0x3c03_fffc, // +3: alias of phys 5 top word
        0x3c05_0000, // +4: alias of phys 2 first word
        0x3c02_0ffe, // +5: straddles 4 KB PagedRam page boundary
        0x9abc_def0, // +6
        0x3c02_001f, // +7: halfword straddling 32 B cache line boundary
        0x3c04_fffc, // +8: last word of 8 MB (phys 0x7f_fffc)
        0x77a5_5a5a, // +9
        0x3c04_ffff, // +10: last byte of 8 MB (phys 0x7f_ffff)
    ]);
    p.l32r(6, b);

    // 1. Unaligned word across two non-adjacent MMU pages, checked via aliased slots.
    p.l32r(2, b + 1)
        .l32r(3, b + 2)
        .rri8(6, 3, 2, 0)
        .rri8(2, 4, 2, 0)
        .rri8(6, 4, 6, 0)
        .l32r(2, b + 3)
        .rri8(2, 4, 2, 0)
        .rri8(6, 4, 6, 4)
        .l32r(2, b + 4)
        .rri8(2, 4, 2, 0)
        .rri8(6, 4, 6, 8);

    // 2. Unaligned word across 4 KB PagedRam page boundary.
    p.l32r(2, b + 5)
        .l32r(3, b + 6)
        .rri8(6, 3, 2, 0)
        .rri8(2, 4, 2, 0)
        .rri8(6, 4, 6, 12)
        .raw(&l8ui(4, 2, 0))
        .rri8(6, 4, 6, 16)
        .raw(&l8ui(4, 2, 3))
        .rri8(6, 4, 6, 20);

    // 3. Halfword straddling a 32 B cache line boundary.
    p.l32r(2, b + 7)
        .l32r(3, b + 6)
        .raw(&s16i(3, 2, 0))
        .raw(&l16ui(4, 2, 0))
        .rri8(6, 4, 6, 24);

    // 4. Last word and last byte of 8 MB PSRAM.
    p.l32r(2, b + 8)
        .l32r(3, b + 9)
        .rri8(6, 3, 2, 0)
        .rri8(2, 4, 2, 0)
        .rri8(6, 4, 6, 28)
        .l32r(2, b + 10)
        .raw(&l8ui(4, 2, 0))
        .rri8(6, 4, 6, 32)
        .raw(&LOOP);

    let mut chip = setup_chip(p.chip(), true, &mmu);
    assert_eq!(chip.run_until(c(4000)), None);
    let w = |chip: &mut Esp32s3, off: u32| chip.load_word(DATA_SRAM + off).unwrap();
    assert_eq!(w(&mut chip, 0), 0x1234_5678);
    assert_eq!(w(&mut chip, 4) >> 16, 0x5678, "low half at phys page 5 top");
    assert_eq!(
        w(&mut chip, 8) & 0xffff,
        0x1234,
        "high half at phys page 2 start"
    );
    assert_eq!(w(&mut chip, 12), 0x9abc_def0);
    assert_eq!(w(&mut chip, 16), 0xf0);
    assert_eq!(w(&mut chip, 20), 0x9a);
    assert_eq!(w(&mut chip, 24), 0xdef0);
    assert_eq!(w(&mut chip, 28), 0x77a5_5a5a);
    assert_eq!(w(&mut chip, 32), 0x77);
}

#[test]
fn accesses_past_8mb_all_refuse_loudly_with_psram_past_end() {
    struct Case {
        name: &'static str,
        op: [u8; 3],
        addr: u32,
        write: bool,
        mmu: &'static [(u32, u32)],
    }
    let cases = [
        Case {
            name: "l32i page 128",
            op: [3 << 4 | 2, 0x20 | 2, 0],
            addr: 0x3c05_0000,
            write: false,
            mmu: &[(5, 0x8080)],
        },
        Case {
            name: "s32i page 128",
            op: [3 << 4 | 2, 0x60 | 2, 0],
            addr: 0x3c05_0000,
            write: true,
            mmu: &[(5, 0x8080)],
        },
        Case {
            name: "l8ui page 0x1ff",
            op: l8ui(3, 2, 0),
            addr: 0x3c05_0000,
            write: false,
            mmu: &[(5, 0x81ff)],
        },
        Case {
            name: "s8i page 128",
            op: s8i(3, 2, 0),
            addr: 0x3c05_0000,
            write: true,
            mmu: &[(5, 0x8080)],
        },
        Case {
            name: "l32i straddling end",
            op: [3 << 4 | 2, 0x20 | 2, 0],
            addr: 0x3c04_fffe,
            write: false,
            mmu: &[(4, 0x807f), (5, 0x8080)],
        },
        Case {
            name: "s32i straddling end",
            op: [3 << 4 | 2, 0x60 | 2, 0],
            addr: 0x3c04_fffe,
            write: true,
            mmu: &[(4, 0x807f), (5, 0x8080)],
        },
    ];

    for case in cases {
        let (mut p, b) = begin_psram_program(&[case.addr]);
        p.l32r(2, b).raw(&case.op).raw(&LOOP);
        let mut chip = setup_chip(p.chip(), true, case.mmu);
        let halt = chip.run_until(c(2000));
        assert!(
            matches!(
                halt,
                Some(Halt::Fault(
                    _,
                    Fault::PsramPastEnd {
                        address: 0x3c05_0000,
                        write,
                        ..
                    }
                )) if write == case.write
            ),
            "{}: expected Fault::PsramPastEnd(0x3c05_0000, write={}), got {halt:?}",
            case.name,
            case.write
        );
    }
}

/// A `CHIP_PU` restart rebuilds the chip from its cold-boot inputs and attaches its PSRAM again,
/// so a chip with PSRAM keeps it and one without stays without.
#[test]
fn a_chip_pu_restart_keeps_the_attached_psram() {
    let mut chip = setup_chip(Program::new(&[]).raw(&LOOP).chip(), true, &[]);
    assert!(chip.soc.has_psram());
    chip.reset_chip_pu();
    assert!(chip.soc.has_psram(), "PSRAM lost across CHIP_PU reset");

    let mut chip = setup_chip(Program::new(&[]).raw(&LOOP).chip(), false, &[]);
    chip.reset_chip_pu();
    assert!(!chip.soc.has_psram());
}

/// The program of `code_runs_from_psram_through_the_icache`, and where it leaves its results:
/// the word each call returned, from `DATA_SRAM`, then the `CCOUNT` before and after the first
/// and the second call from `DATA_SRAM + 0x40`.
fn psram_code_program() -> Program {
    let f1 = returns(0x11);
    let f2 = returns(0x22);
    // A literal, then `l32r a2, <literal>` (`imm16 = -1`) and `ret`: the function loads its
    // result through the instruction bus.
    let f3 = [0x33, u32::from_le_bytes([0x21, 0xff, 0xff, 0x80]), 0];
    let extra = [
        DATA_SRAM,               // +0
        0x3c00_0000,             // +1: data bus, MMU entry 0
        0x3c01_0000,             // +2: data bus, MMU entry 1, PSRAM page 1
        0x4200_0000,             // +3: instruction bus, MMU entry 0
        EXTMEM_DCACHE_SYNC_CTRL, // +4
        EXTMEM_ICACHE_SYNC_CTRL, // +5
        f1[0],                   // +6
        f2[0],                   // +7
        f3[0],                   // +8
        f3[1],                   // +9
        0x4200_0004,             // +10: the third function's entry
        MMU_TABLE,               // +11: MMU entry 0
        0x8001,                  // +12: PSRAM page 1
        EXTMEM_ICACHE_CTRL,      // +13
        0x4202_0000,             // +14: instruction bus, MMU entry 2, flash page 0
    ];
    let (mut p, b) = begin_psram_program(&extra);
    // ICache on: 16 KB, 8-way, 32-byte lines, as IDF's defaults for the S3 set it.
    p.l32r(7, b + 13).movi(8, 0b1011).rri8(6, 8, 7, 0);
    p.l32r(6, b) // a6 = DATA_SRAM
        .l32r(10, b + 1) // a10 = the data bus at MMU entry 0
        .l32r(11, b + 4) // a11 = DCACHE_SYNC_CTRL
        .l32r(12, b + 5) // a12 = ICACHE_SYNC_CTRL
        .l32r(9, b + 3); // a9 = the code address
    let writeback = |p: &mut Program| {
        p.movi(8, 2).rri8(6, 8, 11, 0); // DCache WRITEBACK, every line
    };
    let invalidate = |p: &mut Program| {
        p.movi(8, 1).rri8(6, 8, 12, 0); // ICache INVALIDATE, every line
    };
    let call = |p: &mut Program, slot: u8| {
        p.raw(&callx0(9)).rri8(6, 2, 6, slot);
    };

    // A flash function before the ICache runs: the flash costs no wait.
    p.l32r(9, b + 14);
    call(&mut p, 0); // +0: 0x55
    p.l32r(9, b + 3);

    // 1. Copy f1 into PSRAM through the data bus, write it back, invalidate the ICache and call
    //    it twice, timing both calls, the first once the writeback has left SPI0.
    p.l32r(3, b + 6).rri8(6, 3, 10, 0);
    writeback(&mut p);
    invalidate(&mut p);
    idle(&mut p, 150);
    p.raw(&rsr_ccount(4))
        .raw(&callx0(9))
        .raw(&rsr_ccount(5))
        .rri8(6, 2, 6, 4) // +4: 0x11
        .rri8(6, 4, 6, 0x40)
        .rri8(6, 5, 6, 0x44)
        // `nop.n`, so the second call sits at the first's word alignment and its return pays
        // the same refetch cycle.
        .raw(&[0x3d, 0xf0])
        .raw(&rsr_ccount(4))
        .raw(&callx0(9))
        .raw(&rsr_ccount(5))
        .rri8(6, 4, 6, 0x48)
        .rri8(6, 5, 6, 0x4c);

    // 2. Overwrite it in place with f2, write back, invalidate: the new function runs.
    p.l32r(3, b + 7).rri8(6, 3, 10, 0);
    writeback(&mut p);
    invalidate(&mut p);
    call(&mut p, 8); // +8: 0x22

    // 3. As on the chip, the ICache keeps the line it holds: f1 written back with no ICache
    //    invalidate still runs f2, and the invalidate brings f1 in.
    p.l32r(3, b + 6).rri8(6, 3, 10, 0);
    writeback(&mut p);
    call(&mut p, 12); // +12: 0x22
    invalidate(&mut p);
    call(&mut p, 16); // +16: 0x11

    // 4. The ICache reads PSRAM, not the DCache: f2 stored but not written back is not seen.
    p.l32r(3, b + 7).rri8(6, 3, 10, 0);
    invalidate(&mut p);
    call(&mut p, 20); // +20: 0x11
    writeback(&mut p);
    invalidate(&mut p);
    call(&mut p, 24); // +24: 0x22

    // 5. Copy f3 into PSRAM page 1, remap the code address's MMU entry to it, invalidate, and
    //    call: it runs, and its literal load through the instruction bus reads page 1.
    p.l32r(13, b + 2)
        .l32r(3, b + 8)
        .rri8(6, 3, 13, 0)
        .l32r(3, b + 9)
        .rri8(6, 3, 13, 4);
    writeback(&mut p);
    p.l32r(7, b + 11).l32r(3, b + 12).rri8(6, 3, 7, 0);
    invalidate(&mut p);
    p.l32r(9, b + 10);
    call(&mut p, 28); // +28: 0x33

    // 6. The flash function again, through the running ICache.
    p.l32r(9, b + 14);
    call(&mut p, 32); // +32: 0x55
    p.raw(&LOOP);
    p
}

/// A flash holding `movi a2, 0x55; ret` at its start.
fn psram_code_flash() -> Vec<u8> {
    let mut flash = vec![0xff; 0x1_0000];
    let f = returns(0x55);
    flash[..4].copy_from_slice(&f[0].to_le_bytes());
    flash[4..8].copy_from_slice(&f[1].to_le_bytes());
    flash
}

fn psram_code_chip() -> Esp32s3 {
    setup_chip_with_flash(
        psram_code_program().chip(),
        psram_code_flash(),
        true,
        &[(0, 0x8000), (1, 0x8001), (2, 0)],
    )
}

const PSRAM_CODE_RUN: u64 = 6000;

/// Copies a function into PSRAM, maps it at an instruction-bus address, calls it, overwrites
/// and remaps it, and calls it again, each call returning what the code there now does.
#[test]
fn code_runs_from_psram_through_the_icache() {
    let mut chip = psram_code_chip();
    assert_eq!(chip.run_until(c(PSRAM_CODE_RUN)), None);
    assert_eq!(chip.unmodeled().count(), 0);
    let w = |chip: &mut Esp32s3, off: u32| chip.load_word(DATA_SRAM + off).unwrap();
    let returned: Vec<u32> = (0..9).map(|k| w(&mut chip, 4 * k)).collect();
    assert_eq!(
        returned,
        [0x55, 0x11, 0x22, 0x22, 0x11, 0x11, 0x22, 0x33, 0x55],
        "flash, f1, f2 in place, f2 kept by the ICache, f1, f1 from PSRAM under a dirty \
         DCache line, f2, f3 remapped, flash"
    );
    // The first call misses the ICache once, one 32-byte line from 80 MHz octal DDR PSRAM at
    // 240 MHz. The fetch runs one word ahead: `movi` in word 0 issues once word 1 lands, and
    // `ret` in word 1 once word 2 lands, 92 cycles after the fill starts, where the warm call
    // issues it 1 cycle in.
    let cold = w(&mut chip, 0x44).wrapping_sub(w(&mut chip, 0x40));
    let warm = w(&mut chip, 0x4c).wrapping_sub(w(&mut chip, 0x48));
    assert_eq!(cold - warm, word_ready(2) - 1, "cold {cold} warm {warm}");
    assert_eq!(chip.soc.psram().unwrap().icache_timing().fill_cycles, 123);
}

#[test]
fn code_from_psram_is_chunk_and_rewind_invariant() {
    let results = |chip: &mut Esp32s3| -> Vec<u32> {
        (0..20)
            .map(|k| chip.load_word(DATA_SRAM + 4 * k).unwrap())
            .collect()
    };
    let mut whole = psram_code_chip();
    assert_eq!(whole.run_until(c(PSRAM_CODE_RUN)), None);
    let expected = results(&mut whole);
    for step in [1, 7, 31, 250] {
        let mut split = psram_code_chip();
        let mut t = 0;
        while t < PSRAM_CODE_RUN {
            t = (t + step).min(PSRAM_CODE_RUN);
            assert_eq!(split.run_until(c(t)), None, "step {step}");
        }
        assert_eq!(results(&mut split), expected, "step {step}");
    }
    // Rewinds from inside each phase replay the same calls and cycles.
    for at in [300, 1200, 2500, 4000] {
        let mut live = psram_code_chip();
        assert_eq!(live.run_until(c(at)), None);
        let snapshot = live.clone();
        assert_eq!(live.run_until(c(PSRAM_CODE_RUN)), None);
        live.copy_from(&snapshot);
        assert_eq!(live.run_until(c(PSRAM_CODE_RUN)), None);
        assert_eq!(results(&mut live), expected, "rewound at {at}");
    }
}

/// Writes `ctrl` to `EXTMEM_ICACHE_CTRL_REG`, copies a function returning 0x11 into PSRAM
/// through the data bus, writes it back and calls it at the instruction bus, storing what it
/// returns at `DATA_SRAM`.
fn icache_geometry_chip(ctrl: u32) -> Esp32s3 {
    let f1 = returns(0x11);
    let extra = [
        DATA_SRAM,               // +0
        0x3c00_0000,             // +1: data bus, MMU entry 0
        0x4200_0000,             // +2: instruction bus, MMU entry 0
        EXTMEM_DCACHE_SYNC_CTRL, // +3
        EXTMEM_ICACHE_CTRL,      // +4
        ctrl,                    // +5
        f1[0],                   // +6
        f1[1],                   // +7
    ];
    let (mut p, b) = begin_psram_program(&extra);
    p.l32r(7, b + 4).l32r(8, b + 5).rri8(6, 8, 7, 0);
    p.l32r(6, b).l32r(10, b + 1).l32r(11, b + 3).l32r(9, b + 2);
    p.l32r(3, b + 6)
        .rri8(6, 3, 10, 0)
        .l32r(3, b + 7)
        .rri8(6, 3, 10, 4);
    p.movi(8, 2).rri8(6, 8, 11, 0); // DCache WRITEBACK, every line
    p.raw(&callx0(9)).rri8(6, 2, 6, 0).raw(&LOOP);
    setup_chip(p.chip(), true, &[(0, 0x8000)])
}

/// ESP32-S3 TRM v1.8 §4.3.3.2 and IDF v5.5.1 `Kconfig.cache`
/// (`ESP32S3_INSTRUCTION_CACHE_LINE_16B` depends on `ESP32S3_INSTRUCTION_CACHE_16KB`): a 32 KB
/// ICache has no 16-byte lines. Code fetched through one ends the run, and every geometry the
/// chip has runs.
#[test]
fn an_icache_geometry_the_chip_lacks_refuses() {
    const WAY_MODE: u32 = 1 << 1;
    const SIZE_MODE: u32 = 1 << 2;
    const BLOCKSIZE_MODE: u32 = 1 << 3;
    for ways in [0, WAY_MODE] {
        let mut chip = icache_geometry_chip(SIZE_MODE | ways);
        let halt = chip.run_until(c(2000));
        assert!(
            matches!(
                halt,
                Some(Halt::Fault(
                    _,
                    Fault::Refused(Refused::Register("EXTMEM", "icache_geometry"), _)
                ))
            ),
            "32 KB ICache, 16 B lines, ways bit {ways:#x}: got {halt:?}"
        );
    }
    for ctrl in [
        0,
        WAY_MODE,
        BLOCKSIZE_MODE,
        WAY_MODE | BLOCKSIZE_MODE,
        SIZE_MODE | BLOCKSIZE_MODE,
        SIZE_MODE | WAY_MODE | BLOCKSIZE_MODE,
    ] {
        let mut chip = icache_geometry_chip(ctrl);
        assert_eq!(chip.run_until(c(2000)), None, "ctrl {ctrl:#x}");
        assert_eq!(chip.load_word(DATA_SRAM).unwrap(), 0x11, "ctrl {ctrl:#x}");
    }
}

/// ESP32-S3 TRM v1.8 §4.3.3.2 and IDF v5.5.1 `Kconfig.cache`
/// (`ESP32S3_DATA_CACHE_LINE_16B` depends on a 16 KB or 32 KB data cache): a 64 KB DCache has
/// no 16-byte lines. A PSRAM load or store through one ends the run, and the 32 KB DCache with
/// 16-byte lines runs.
#[test]
fn a_dcache_geometry_the_chip_lacks_refuses() {
    let chip = |ctrl: u32, store: bool| {
        let (mut p, b) = begin_psram_program(&[EXTMEM_DCACHE_CTRL, ctrl, 0x3c00_0000]);
        p.l32r(7, b).l32r(8, b + 1).rri8(6, 8, 7, 0).l32r(4, b + 2);
        if store {
            p.rri8(6, 8, 4, 0);
        } else {
            p.rri8(2, 5, 4, 0);
        }
        p.raw(&LOOP);
        setup_chip(p.chip(), true, &[(0, 0x8000)])
    };
    // Enable, `SIZE_MODE` 64 KB, `BLOCKSIZE_MODE` 16 B.
    for store in [false, true] {
        let halt = chip(1 | 1 << 2, store).run_until(c(1000));
        assert!(
            matches!(
                halt,
                Some(Halt::Fault(
                    _,
                    Fault::Refused(Refused::Register("EXTMEM", "dcache_geometry"), _)
                ))
            ),
            "64 KB DCache, 16 B lines, store {store}: got {halt:?}"
        );
        // 32 KB with 16 B lines, and 64 KB with 32 B and 64 B lines.
        for ctrl in [1, 1 | 1 << 2 | 1 << 3, 1 | 1 << 2 | 2 << 3] {
            assert_eq!(
                chip(ctrl, store).run_until(c(1000)),
                None,
                "ctrl {ctrl:#x}, store {store}"
            );
        }
    }
}

/// The data-bus address of PSRAM page 0 through MMU slot 0, where a GDMA buffer lies.
const PSRAM_BUFFER: u32 = 0x3c00_0000;
const GDMA_DESCRIPTOR: u32 = DATA_SRAM;
const SENSITIVE: u32 = 0x600c_1000;

/// A chip with PSRAM on MMU slot 0 unless `psram` is false, the 8 bytes 1 to 8 stored at
/// `PSRAM_BUFFER` through the data cache, which holds them dirty, written back first when
/// `writeback` is set, GDMA's and SPI2's clocks on, the stores of `before`, and then an SPI2
/// transfer of the 8 bytes from the GDMA descriptor at `GDMA_DESCRIPTOR` naming `buffer`, started
/// at cycle 60, at the crystal, sending until cycle 124. GDMA's link starts at least 40 cycles
/// before, which gives its first burst from PSRAM time to land, as ESP-IDF's
/// `SPI_EDMA_SETUP_TIME_US` does. A start that ends the run is refused at its store.
fn psram_transfer(psram: bool, writeback: bool, buffer: u32, before: &[(u32, u32)]) -> Esp32s3 {
    let mut program = Program::new(&[]);
    program.raw(&LOOP);
    let mut chip = setup_chip(program.chip(), psram, &[(0, 0x8000)]);
    let soc = &mut chip.soc;
    let head: u32 = 1 << 31 | 1 << 30 | 8 << 12 | 8;
    let descriptor: Vec<u8> = [head, buffer, 0]
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .collect();
    soc.poke(GDMA_DESCRIPTOR, &descriptor);
    let mut stores = Vec::new();
    if psram {
        stores.extend([(PSRAM_BUFFER, 0x0403_0201), (PSRAM_BUFFER + 4, 0x0807_0605)]);
    }
    if writeback {
        stores.extend([
            (EXTMEM_DCACHE_SYNC_ADDR, PSRAM_BUFFER),
            (EXTMEM_DCACHE_SYNC_SIZE, 1),
            (EXTMEM_DCACHE_SYNC_CTRL, 1 << 1),
        ]);
    }
    stores.extend([(SYSTEM + 0x1c, 0x640), (SYSTEM + 0x24, 0x1be)]);
    stores.extend_from_slice(before);
    stores.extend([
        (GDMA + 0xa8, 0),
        (GDMA + 0x80, GDMA_DESCRIPTOR & 0xf_ffff | 1 << 21),
        (SPI2 + 0x10, 1 << 27),
        (SPI2 + 0x1c, 63),
        (SPI2 + 0x30, 1 << 28),
        (SPI2 + 0xe8, 0x3),
        (SPI2, 1 << 23),
    ]);
    assert!(stores.len() < 20);
    for (k, &(address, value)) in stores.iter().enumerate() {
        assert_eq!(
            soc.bus()
                .store(Cycle(k as u64), address, Width::Word, value),
            Ok(()),
            "{address:#x}"
        );
    }
    let start = soc.bus().store(Cycle(60), SPI2, Width::Word, 1 << 24);
    let ended = soc.ending.is_some();
    assert_eq!(start, if ended { Err(Exit::Stop) } else { Ok(()) });
    chip
}

/// The bytes the transfers of `chip` send, run to their end.
fn sent(chip: &mut Esp32s3) -> Vec<Vec<u8>> {
    assert_eq!(chip.soc.ending, None);
    let mut got = Vec::new();
    while let Some(halt) = chip.run_until(c(400)) {
        assert!(
            matches!(halt, Halt::Change { record: true, .. }),
            "{halt:?}"
        );
        got.extend(chip.take_transfers().map(|transfer| transfer.data));
    }
    got
}

/// GDMA reads a PSRAM buffer from the PSRAM array through the MMU, not through the data cache
/// (ESP32-S3 TRM v1.8 §3.3 and §4.3.4). Bytes the CPU stored that the cache holds dirty are not
/// sent: the array's zeros go instead, as on the chip, where software must write the lines back
/// first. Once `EXTMEM_DCACHE_SYNC_CTRL_REG`'s write-back, which IDF's `esp_cache_msync` with
/// `ESP_CACHE_MSYNC_FLAG_DIR_C2M` runs, has written them, the bytes go.
#[test]
fn gdma_sends_a_psram_buffer_from_the_array_not_the_cache() {
    let mut stale = psram_transfer(true, false, PSRAM_BUFFER, &[]);
    assert_eq!(sent(&mut stale), [vec![0; 8]]);
    let mut written = psram_transfer(true, true, PSRAM_BUFFER, &[]);
    assert_eq!(sent(&mut written), [vec![1, 2, 3, 4, 5, 6, 7, 8]]);
    // The CPU reads its own bytes through the cache either way.
    assert_eq!(
        stale
            .soc
            .bus()
            .load(Cycle(500), PSRAM_BUFFER + 4, Width::Word),
        Ok(0x0807_0605)
    );
}

/// While a transfer sends from a PSRAM buffer, a store into it lands in the data cache, and a
/// write-back that carries it into the array ends the run, as a store into an SRAM buffer does.
/// A write-back of another line, or one after the transfer, lands.
#[test]
fn a_write_back_into_a_psram_buffer_a_transfer_sends_from_ends_the_run() {
    // The stores of a write-back of the line at `addr`, the last one's result.
    let sync = |chip: &mut Esp32s3, cycle: u64, addr: u32| {
        let soc = &mut chip.soc;
        let mut last = Ok(());
        for (k, (address, value)) in [
            (addr, 0xffff_ffff),
            (EXTMEM_DCACHE_SYNC_ADDR, addr),
            (EXTMEM_DCACHE_SYNC_SIZE, 1),
            (EXTMEM_DCACHE_SYNC_CTRL, 1 << 1),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(last, Ok(()));
            last = soc
                .bus()
                .store(Cycle(cycle + k as u64), address, Width::Word, value);
        }
        last
    };
    let mut chip = psram_transfer(true, true, PSRAM_BUFFER, &[]);
    assert_eq!(sync(&mut chip, 61, PSRAM_BUFFER + 4), Err(Exit::Stop));
    let refused = Refused::Register("GDMA", "buffer_write");
    assert_eq!(chip.soc.ending, Some(Ending::Refused(refused)));

    let mut chip = psram_transfer(true, true, PSRAM_BUFFER, &[]);
    assert_eq!(sync(&mut chip, 61, PSRAM_BUFFER + 0x100), Ok(()));
    assert_eq!(sync(&mut chip, 130, PSRAM_BUFFER), Ok(()));
    assert_eq!(sent(&mut chip), [vec![1, 2, 3, 4, 5, 6, 7, 8]]);
}

/// A PSRAM buffer GDMA cannot read ends the run at the start of the transfer: an external RAM
/// page the MMU maps to no PSRAM, a chip with no PSRAM, an EDMA permission that bars SPI2 from
/// the area (TRM v1.8 §3.4.10), whose reject interrupt the model does not raise, and the reserved
/// block size 3 of `GDMA_OUT_EXT_MEM_BK_SIZE_CH0`.
#[test]
fn a_psram_buffer_gdma_cannot_read_ends_the_run() {
    let refused = |setting| Some(Ending::Setting("SPI2", setting));
    let unmapped = psram_transfer(true, true, PSRAM_BUFFER + 0x1_0000, &[]);
    assert_eq!(unmapped.soc.ending, refused(Setting::DmaExternal));
    let absent = psram_transfer(false, false, PSRAM_BUFFER, &[]);
    assert_eq!(absent.soc.ending, refused(Setting::DmaExternal));
    let barred = psram_transfer(true, true, PSRAM_BUFFER, &[(SENSITIVE + 0x2bc, 0xc)]);
    assert_eq!(barred.soc.ending, refused(Setting::DmaPermission));
    let area0 = [(SENSITIVE + 0x2ac, 1)];
    let below = psram_transfer(true, true, PSRAM_BUFFER, &area0);
    assert_eq!(below.soc.ending, refused(Setting::DmaPermission));
    let mut other = psram_transfer(true, true, PSRAM_BUFFER, &[(SENSITIVE + 0x2c4, 0)]);
    assert_eq!(
        sent(&mut other),
        [vec![1, 2, 3, 4, 5, 6, 7, 8]],
        "SPI3's bits"
    );
    let reserved = psram_transfer(true, true, PSRAM_BUFFER, &[(GDMA + 0x64, 3 << 13)]);
    assert_eq!(reserved.soc.ending, refused(Setting::DmaBlockSize));
    let mut sized = psram_transfer(true, true, PSRAM_BUFFER, &[(GDMA + 0x64, 2 << 13)]);
    assert_eq!(
        sent(&mut sized),
        [vec![1, 2, 3, 4, 5, 6, 7, 8]],
        "64-byte blocks"
    );
}
