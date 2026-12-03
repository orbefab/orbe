//! Whole-chip tests for 8 MB octal DDR PSRAM over SPI0/SPI1 CS1, MMU bit 15 data-bus mapping,
//! DCache timing and sync, chunk/rewind invariance, and loud refusals for ungated or unmodeled
//! paths (instruction fetch/load from PSRAM, GDMA to/from PSRAM, ECC, and non-octal modes).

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
const SPI_MEM_SPI_SMEM_DDR: u32 = crate::s3::psram::SPI0_SMEM_DDR;
const SPI_MEM_CORE_CLK_SEL: u32 = crate::s3::psram::SPI0_CORE_CLK_SEL;

const EXTMEM_DCACHE_CTRL: u32 = EXTMEM + crate::s3::psram::EXTMEM_DCACHE_CTRL;
const EXTMEM_DCACHE_SYNC_CTRL: u32 = EXTMEM + crate::s3::psram::EXTMEM_DCACHE_SYNC_CTRL;
const EXTMEM_DCACHE_SYNC_ADDR: u32 = EXTMEM + crate::s3::psram::EXTMEM_DCACHE_SYNC_ADDR;
const EXTMEM_DCACHE_SYNC_SIZE: u32 = EXTMEM + crate::s3::psram::EXTMEM_DCACHE_SYNC_SIZE;

const SYSCON_SRAM_ACE0_ATTR: u32 = SYSCON + 0x5c;

const DATA_SRAM: u32 = 0x3fcb_0000;

/// 24-bit `RSR at, CCOUNT` (`op0=0, t=at, sr=234 (0xea), op1=3, op2=0`).
fn rsr_ccount(t: u8) -> [u8; 3] {
    [t << 4, 234, 0x03]
}

/// 24-bit `S8I at, as, imm8` (`op0=2, r=4, s=as, t=at, imm8`).
fn s8i(t: u8, s: u8, offset: u8) -> [u8; 3] {
    [t << 4 | 2, 0x40 | s, offset]
}

/// 24-bit `JX as` (`op0=0, r=0, s=as, t=0, op1=0, op2=0, n=2` -> `0x0000_a0 | (s << 8)`).
fn jx(s: u8) -> [u8; 3] {
    [0xa0, s, 0x00]
}

/// Attaches a 64 KB blank flash, seeds the SPI0/EXTMEM/SYSCON registers that flash boot leaves
/// present, maps the given MMU slots, optionally enables 8 MB octal PSRAM, and disables the
/// flashboot watchdog.
fn setup_chip(mut chip: Esp32s3, with_psram: bool, mmu_entries: &[(u32, u32)]) -> Esp32s3 {
    let mut flash = Flash::new(vec![0xff; 0x1_0000].into());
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
    // DCache enabled: 32 KB, 8-way, 32 B line (EXTMEM_DCACHE_CTRL = 0x0000_0009).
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
    // Configure 240 MHz + 80 MHz Octal DDR PSRAM + 32 KB 8-way 32 B DCache, then:
    //  1. Cold load at 0x3c00_0000 -> miss (+116 cycles)
    //  2. Warm load at 0x3c00_0004 (same 32 B line) -> hit (+0 cycles)
    //  3. Invalidate 0x3c00_0000 via EXTMEM_DCACHE_SYNC_CTRL -> next load misses (+116 cycles)
    //  4. Store 8 dirty lines in set 0 (stride 4096 B across 0x3c00_0000..0x3c00_7000), then
    //     load 9th line in set 0 (0x3c00_8000) -> dirty eviction (+116 + 101 = +217 cycles)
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
        32,                      // +4: sync size
        1 << 0,                  // +5: EXTMEM_DCACHE_INVALIDATE_ENA
        DATA_SRAM,               // +6: results buffer in internal SRAM
        0x3c00_1000,             // +7..+14: set 0 ways 1..7 and way 8 (evict trigger)
        0x3c00_2000,
        0x3c00_3000,
        0x3c00_4000,
        0x3c00_5000,
        0x3c00_6000,
        0x3c00_7000,
        0x3c00_8000,
        0x3c01_0000, // +15: psram page 1
        0xdead_beef, // +16: test word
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

    // Invalidate 32 B at 0x3c00_0000 via EXTMEM_DCACHE_SYNC_CTRL.
    program
        .l32r(7, base_idx + 1)
        .rri8(6, 2, 7, 0) // SYNC_ADDR = 0x3c00_0000
        .l32r(7, base_idx + 2)
        .l32r(8, base_idx + 4)
        .rri8(6, 8, 7, 0) // SYNC_SIZE = 32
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

    // Dirty all 8 ways of set 0 (0x3c00_0000 .. 0x3c00_7000).
    program.l32r(9, base_idx + 16); // a9 = 0xdead_beef
    program.rri8(6, 9, 2, 0); // s32i at 0x3c00_0000 (hit -> dirty)
    for way in 1..8 {
        program.l32r(7, base_idx + 6 + way).rri8(6, 9, 7, 0);
    }

    // Sample 4: load 9th address in set 0 (0x3c00_8000) -> dirty eviction + fill -> [DATA_SRAM + 24..28]
    program
        .l32r(7, base_idx + 14) // 0x3c00_8000
        .raw(&rsr_ccount(4))
        .rri8(2, 3, 7, 0) // l32i a3, a7, 0 (dirty eviction + fill)
        .raw(&rsr_ccount(5))
        .rri8(6, 4, 6, 24)
        .rri8(6, 5, 6, 28);

    // Store and reload byte/word on page 1 (0x3c01_0000) -> [DATA_SRAM + 32].
    program
        .l32r(7, base_idx + 15) // 0x3c01_0000
        .rri8(6, 9, 7, 0) // s32i 0xdead_beef
        .raw(&s8i(8, 7, 1)) // s8i a8 (=1) at +1 -> 0xdead_01ef
        .rri8(2, 3, 7, 0) // l32i back
        .rri8(6, 3, 6, 32)
        .raw(&LOOP);

    let mut chip = setup_chip(program.chip(), true, &[(0, 0x8000), (1, 0x8001)]);
    assert_eq!(chip.run_until(c(2000)), None);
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

    // Warm hit executes just `rsr` + `l32i` (2 cycles, 0 wait cycles).
    assert_eq!(warm_hit, 2, "DCache hit cycles");
    // Clean miss adds 116 CPU cycles at 240 MHz / 80 MHz Octal DDR.
    assert_eq!(cold_miss - warm_hit, 116, "cold miss wait cycles");
    assert_eq!(after_inv_miss, cold_miss, "invalidate restores miss cost");
    // Dirty eviction adds writeback (101) + fill (116) = 217 CPU cycles.
    assert_eq!(
        dirty_evict - warm_hit,
        116 + 101,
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
    // 1. Fetching instructions from IROM mapped to PSRAM (MMU bit 15) refuses loudly.
    let mut jump = Program::new(&[0x4200_0000]);
    jump.l32r(2, 0).raw(&jx(2));
    let mut chip = setup_chip(jump.chip(), true, &[(0, 0x8000)]);
    let halt = chip.run_until(c(200));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::Refused(Refused::Register("EXTMEM", "psram_fetch"), _)
            ))
        ),
        "IROM PSRAM fetch: got {halt:?}"
    );

    // 2. Loading data through the IROM window mapped to PSRAM refuses loudly.
    let mut iload = Program::new(&[0x4200_0000]);
    iload.l32r(2, 0).rri8(2, 3, 2, 0).raw(&LOOP);
    let mut chip = setup_chip(iload.chip(), true, &[(0, 0x8000)]);
    let halt = chip.run_until(c(200));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::Refused(Refused::Register("EXTMEM", "psram_ibus"), _)
            ))
        ),
        "IROM PSRAM load: got {halt:?}"
    );

    // 3. GDMA OUT transfer whose descriptor buffer points into PSRAM refuses loudly.
    let desc = DATA_SRAM;
    let gdma_pairs = vec![
        // Enable SPI2 clock (SYSTEM_PERIP_CLK_EN0_REG bit 6) and GDMA clock + release reset.
        (SYSTEM + 0x18, 1 << 6),
        (SYSTEM + 0x1c, 1 << 6),
        (SYSTEM + 0x24, 0),
        // Descriptor in SRAM pointing to buffer 0x3c00_0000 (4 bytes, OWNER|SUC_EOF).
        (desc, (1 << 31) | (1 << 30) | (4 << 12) | 4),
        (desc + 4, 0x3c00_0000),
        (desc + 8, 0),
        // Configure GDMA CH0 OUT for SPI2 (peri 0) and start link.
        (GDMA + 0x60 + 0x48, 0),
        (GDMA + 0x60 + 0x20, (desc & 0xf_ffff) | (1 << 21)),
        // Configure SPI2 CLK_GATE, DMA_CONF (DMA_TX_ENA = 1 << 28) and start a 32-bit MOSI transfer.
        (SPI2 + 0xe8, 0x3),
        (SPI2 + 0x30, 1 << 28),
        (SPI2 + 0x10, 1 << 27), // SPI_USR_MOSI
        (SPI2 + 0x1c, 31),      // 32 bits
        (SPI2, 1 << 23),        // SPI_UPDATE
        (SPI2, 1 << 24),        // SPI_USR
    ];
    let mut chip = setup_chip(stores(&gdma_pairs).chip(), true, &[(0, 0x8000)]);
    let halt = chip.run_until(c(1000));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::Setting("SPI2", Setting::DmaDescriptor, _)
            ))
        ),
        "GDMA from PSRAM: got {halt:?}"
    );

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
