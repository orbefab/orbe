//! The decode tables the cores keep, which run an instruction again without a fetch while the
//! chip's code version holds. Each test changes code a core has already run, in one of the ways
//! the version watches, and checks that the core runs what memory holds now. A table that kept
//! the old decode would run the old op, and each test names the value that op leaves.

use orbe_xtensa::Config;

use super::dual::{boot_rom, chip as dual_chip};
use super::*;

/// SRAM from `0x4037_8000` on the instruction bus, which the data bus sees at `0x3fc8_8000`.
const IRAM: u32 = 0x4037_8000;
const DRAM: u32 = 0x3fc8_8000;
const RTC_FAST: u32 = 0x600f_e000;
const MMU_TABLE: u32 = 0x600c_5000;
const IROM: u32 = 0x4200_0000;

/// `movi.n a5, n` and `nop.n`, one word.
fn movi_n_a5(n: u8) -> [u8; 4] {
    [0x0c, n << 4 | 5, 0x3d, 0xf0]
}

/// `movi.n a7, 7` and `nop.n`, one word.
const A7_IS_7: [u8; 4] = [0x0c, 0x77, 0x3d, 0xf0];
/// `nop.n` twice.
const NOPS: [u8; 4] = [0x3d, 0xf0, 0x3d, 0xf0];

fn says(bytes: &[u8], text: &str) {
    let decoded = orbe_xtensa::Esp32s3::decode(bytes, IRAM).expect("bytes");
    assert_eq!(orbe_xtensa::Esp32s3::render(&decoded), text);
}

#[test]
fn the_words_say_what_the_tests_name() {
    says(&movi_n_a5(1)[..2], "movi.n\ta5, 1");
    says(&movi_n_a5(2)[2..], "nop.n");
    says(&A7_IS_7[..2], "movi.n\ta7, 7");
    says(&[0xc0, 0x04, 0x00], "callx0\ta4");
    says(&[0x0d, 0xf0], "ret.n");
    let mut program = Program::new(&[]);
    program.or(8, 3, 4).add(7, 7, 5);
    says(&program.code[..3], "or\ta8, a3, a4");
    says(&program.code[3..], "add\ta7, a7, a5");
}

impl Program {
    /// A `j` to the next word boundary, then nothing up to it, so the next op starts a word.
    fn align(&mut self) -> &mut Program {
        if self.pc().is_multiple_of(4) {
            return self;
        }
        let to = (self.pc() + 3).next_multiple_of(4);
        self.j(to);
        while self.pc() < to {
            self.raw(&[0]);
        }
        self
    }
}

/// From `base`: runs the word `movi.n a5, 1; nop.n`, stores the word `movi.n a5, 2; nop.n` over
/// it at `store_at(word)`, runs it again and spins. `a5` ends at 2, and at 1 if the second pass
/// ran the decode of the first.
fn rewrites_itself(base: u32, store_at: impl Fn(u32) -> u32) -> Program {
    let mut program = Program::at(base, &[0, u32::from_le_bytes(movi_n_a5(2))]);
    program.l32r(2, 0).l32r(3, 1).movi(6, 0).align();
    let site = program.pc();
    program.literals[0] = store_at(site);
    let done = site + 4 + 12;
    program
        .raw(&movi_n_a5(1))
        .bnez(6, done)
        .movi(6, 1)
        .s32i(3, 2, 0)
        .j(site);
    assert_eq!(program.pc(), done);
    program.raw(&LOOP);
    program
}

fn a5_after(chip: &mut Esp32s3, through: u64) -> u32 {
    while chip.run_until(c(through)).is_some() {}
    chip.cores.core(CoreId::Pro).a(5)
}

#[test]
fn a_store_through_the_data_bus_over_a_run_op_runs_the_new_op() {
    let program = rewrites_itself(IRAM, |site| site - IRAM + DRAM);
    let mut chip = Esp32s3::new(&[], program.entry(), [(IRAM, &program.image()[..])], None);
    assert_eq!(a5_after(&mut chip, 200), 2);
}

#[test]
fn a_store_through_the_instruction_bus_over_a_run_op_runs_the_new_op() {
    let program = rewrites_itself(IRAM, |site| site);
    let mut chip = Esp32s3::new(&[], program.entry(), [(IRAM, &program.image()[..])], None);
    assert_eq!(a5_after(&mut chip, 200), 2);
}

#[test]
fn a_store_over_a_run_op_in_rtc_fast_memory_runs_the_new_op() {
    let program = rewrites_itself(RTC_FAST, |site| site);
    let no_segments: [(u32, &[u8]); 0] = [];
    let mut chip = Esp32s3::new(&[], program.entry(), no_segments, None);
    chip.soc.poke(RTC_FAST, &program.image());
    assert_eq!(a5_after(&mut chip, 200), 2);
}

/// A store to the MMU table moves the instruction-bus page under a PC the core has run. Flash
/// page 0 holds `movi.n a5, 1; ret.n` and page 1 holds `movi.n a5, 2; ret.n`. The code calls
/// `0x4200_0000` through page 0, maps page 1 there, and calls it again.
#[test]
fn a_remap_of_the_flash_under_a_run_op_runs_the_new_page() {
    let mut program = Program::new(&[MMU_TABLE, IROM]);
    let callx0_a4 = [0xc0, 0x04, 0x00];
    program
        .l32r(2, 0)
        .l32r(4, 1)
        .raw(&callx0_a4)
        .movi(3, 1)
        .s32i(3, 2, 0)
        .raw(&callx0_a4)
        .raw(&LOOP);
    let mut bytes = vec![0u8; 0x2_0000];
    bytes[..4].copy_from_slice(&[0x0c, 0x15, 0x0d, 0xf0]);
    bytes[0x1_0000..0x1_0004].copy_from_slice(&[0x0c, 0x25, 0x0d, 0xf0]);
    let mut flash = Flash::new(bytes.into());
    flash.write_mmu(0, 0);
    let mut chip = program.chip_on(&[]);
    chip.soc.attach_flash(flash);
    assert_eq!(a5_after(&mut chip, 200), 2);
    assert_eq!(chip.cores.core(CoreId::Pro).pc(), program.pc() - 3);
}

/// Rewriting a mapped flash page through SPI1 invalidates the cores' decode tables so a second
/// call into the same IROM address runs the newly programmed instruction, and accessing IROM
/// while WIP is still set fails loudly with `FlashRefusal::Busy(None)`.
#[test]
fn a_flash_rewrite_under_a_run_op_runs_the_new_op() {
    const SPI1: u32 = 0x6000_2000;
    const WREN: u32 = 1 << 30;
    const SE: u32 = 1 << 24;
    const PP: u32 = 1 << 25;
    const RDSR: u32 = 1 << 27;
    let callx0_a4 = [0xc0, 0x04, 0x00];
    // Calls IROM (`movi.n a5, 1; ret.n`), erases sector 0 via SPI1, polls RDSR until WIP clears,
    // programs `movi.n a5, 2; ret.n` at offset 0 via SPI1, polls RDSR until WIP clears, and
    // calls IROM again.
    let new_word = u32::from_le_bytes([0x0c, 0x25, 0x0d, 0xf0]);
    let mut program = Program::new(&[SPI1, IROM, WREN, SE, PP, RDSR, new_word, 4 << 24]);
    program
        .l32r(2, 0) // a2 = SPI1
        .l32r(4, 1) // a4 = IROM
        .raw(&callx0_a4) // first call: a5 = 1
        .l32r(3, 2) // WREN
        .s32i(3, 2, 0)
        .movi(3, 0)
        .s32i(3, 2, 0x04) // ADDR = 0
        .l32r(3, 3) // FLASH_SE
        .s32i(3, 2, 0);
    // Poll RDSR until WIP (bit 0) clears.
    let poll_se = program.pc();
    program
        .l32r(3, 5) // FLASH_RDSR
        .s32i(3, 2, 0)
        .rri8(2, 6, 2, 0x2c) // l32i a6, a2, RD_STATUS (0x2c)
        .movi(7, 1)
        .raw(&[0x60, 0x76, 0x10]) // and a7, a6, a7
        .bnez(7, poll_se);
    // Program new_word (4 bytes) at address 0.
    program
        .l32r(3, 2) // WREN
        .s32i(3, 2, 0)
        .l32r(3, 6) // new_word
        .s32i(3, 2, 0x58) // W0
        .l32r(3, 7) // ADDR = (4 << 24) | 0
        .s32i(3, 2, 0x04)
        .l32r(3, 4) // FLASH_PP
        .s32i(3, 2, 0);
    let poll_pp = program.pc();
    program
        .l32r(3, 5) // FLASH_RDSR
        .s32i(3, 2, 0)
        .rri8(2, 6, 2, 0x2c)
        .movi(7, 1)
        .raw(&[0x60, 0x76, 0x10]) // and a7, a6, a7
        .bnez(7, poll_pp)
        .raw(&callx0_a4) // second call: must fetch and run `movi.n a5, 2; ret.n`
        .raw(&LOOP);

    let mut bytes = vec![0xffu8; 0x1_0000];
    bytes[..4].copy_from_slice(&[0x0c, 0x15, 0x0d, 0xf0]);
    let mut flash = Flash::new(bytes.into());
    flash.write_mmu(0, 0);
    let mut chip = program.chip_on(&[]);
    chip.soc.attach_flash(flash);
    // 40 MHz crystal: 40 ms sector erase + 0.55 ms page program = 1.622M cycles.
    assert_eq!(a5_after(&mut chip, 1_800_000), 2);
    assert_eq!(chip.cores.core(CoreId::Pro).pc(), program.pc() - 3);

    // Calling IROM immediately after starting a flash erase (without waiting for WIP=0) fails loudly.
    let mut busy_prog = Program::new(&[SPI1, IROM, WREN, SE]);
    busy_prog
        .l32r(2, 0)
        .l32r(4, 1)
        .l32r(3, 2)
        .s32i(3, 2, 0)
        .movi(3, 0)
        .s32i(3, 2, 0x04)
        .l32r(3, 3)
        .s32i(3, 2, 0)
        .raw(&callx0_a4)
        .raw(&LOOP);
    let mut flash2 = Flash::new(vec![0xffu8; 0x1_0000].into());
    flash2.write_mmu(0, 0);
    let mut chip2 = busy_prog.chip_on(&[]);
    chip2.soc.attach_flash(flash2);
    let halt = chip2.run_until(c(500));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::FlashCommand(FlashRefusal::Busy(None), _)
            ))
        ),
        "expected Busy fault on IROM fetch during erase, got {halt:?}"
    );

    // Loading from DROM while WIP is set also fails loudly with FlashRefusal::Busy(None).
    const DROM: u32 = 0x3c00_0000;
    let mut busy_load = Program::new(&[SPI1, DROM, WREN, SE]);
    busy_load
        .l32r(2, 0)
        .l32r(4, 1)
        .l32r(3, 2)
        .s32i(3, 2, 0)
        .movi(3, 0)
        .s32i(3, 2, 0x04)
        .l32r(3, 3)
        .s32i(3, 2, 0)
        .rri8(2, 5, 4, 0) // l32i a5, a4, 0
        .raw(&LOOP);
    let mut flash3 = Flash::new(vec![0xffu8; 0x1_0000].into());
    flash3.write_mmu(0, 0);
    let mut chip3 = busy_load.chip_on(&[]);
    chip3.soc.attach_flash(flash3);
    let halt = chip3.run_until(c(500));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::FlashCommand(FlashRefusal::Busy(None), _)
            ))
        ),
        "expected Busy fault on DROM load during erase, got {halt:?}"
    );

    // So no loop that loads from flash may be skipped until the erase is over.
    let bus = chip3.soc.bus();
    assert!(!bus.steady_word(Cycle(500), DROM));
    assert!(bus.steady_word(Cycle(1 << 40), DROM));
}

/// A loop may skip passes over loads from SRAM, the ROM and flash, and over no register, RTC
/// memory or, with PSRAM and its caches, flash.
#[test]
fn the_words_a_skipped_pass_may_load_hold_still() {
    const DROM: u32 = 0x3c00_0000;
    let flash = || {
        let mut flash = Flash::new(vec![0u8; 0x1_0000].into());
        flash.write_mmu(0, 0);
        flash
    };
    let mut chip = Program::new(&[]).raw(&LOOP).chip_on(&[]);
    chip.soc.attach_flash(flash());
    let bus = chip.soc.bus();
    for steady in [DRAM, IRAM, IROM, DROM] {
        assert!(bus.steady_word(Cycle(0), steady), "{steady:#x}");
    }
    for moves in [SYSTEM, MMU_TABLE, RTC_FAST] {
        assert!(!bus.steady_word(Cycle(0), moves), "{moves:#x}");
    }
    let chip = Program::new(&[]).raw(&LOOP).chip_on(&[]);
    let mut chip = super::psram::setup_chip(chip, true, &[]);
    chip.soc.attach_flash(flash());
    assert!(!chip.soc.bus().steady_word(Cycle(0), DROM));
}

/// The PRO CPU starts the APP CPU and spins on two `nop.n` until `a7` is set. The APP CPU waits,
/// then stores `movi.n a7, 7; nop.n` over them through the data bus. The PRO CPU runs it on its
/// next pass and leaves the loop.
#[test]
fn a_store_by_the_other_core_over_a_run_op_runs_the_new_op() {
    let app_at = IRAM + 0x1000;
    let mut app = Program::at(app_at, &[0, u32::from_le_bytes(A7_IS_7)]);
    let mut pro = Program::at(IRAM, &[SYSTEM, app.entry()]);
    pro.l32r(2, 0).l32r(4, 1).release().movi(7, 0).align();
    let site = pro.pc();
    pro.raw(&NOPS).beqz(7, site).raw(&LOOP);
    app.literals[0] = site - IRAM + DRAM;
    app.l32r(2, 0)
        .l32r(3, 1)
        .delay(4, 40)
        .s32i(3, 2, 0)
        .raw(&LOOP);
    let mut chip = dual_chip(&pro, &boot_rom(), &[&app]);
    while chip.run_until(c(2000)).is_some() {}
    let core = chip.cores.core(CoreId::Pro);
    assert_eq!((core.a(7), core.pc()), (7, site + 7));
}

/// A rewind puts back the code a copy held, and the core runs that code, not what it decoded
/// after the copy was taken. The loop runs the word at `BASE`, `movi.n a5, n; nop.n`, and jumps
/// back to it. The run ahead and the rewound run each move the code once, to the same version.
#[test]
fn a_rewound_chip_runs_the_code_it_holds_and_not_what_it_ran_ahead() {
    let mut program = Program::new(&[]);
    program.raw(&movi_n_a5(1)).j(BASE);
    let mut chip = program.chip_on(&[]);
    assert_eq!(a5_after(&mut chip, 50), 1);
    let copy = chip.clone();
    chip.soc.poke(BASE, &movi_n_a5(2));
    assert_eq!(a5_after(&mut chip, 100), 2);
    chip.copy_from(&copy);
    chip.soc.poke(BASE, &movi_n_a5(3));
    assert_eq!(a5_after(&mut chip, 100), 3);
}

/// The code enables GPIO4's and GPIO21's inputs, polls `GPIO_IN` until one of them rises, stores
/// `movi.n a5, 2; nop.n` over the word at `site` when GPIO4 is high, and jumps to `site`, which
/// holds `movi.n a5, 1; nop.n` and spins. No fetch reads `site`'s line before the jump, so the
/// store moves no version.
fn stores_when_gpio4_is_high() -> (Program, u32) {
    let gpio_input = 1 << 12 | 1 << 9;
    let movi_2 = u32::from_le_bytes(movi_n_a5(2));
    let pads = 1 << 4 | 1 << 21;
    let mut program = Program::new(&[GPIO, 1 << 4, movi_2, 0, IO_MUX, gpio_input, pads]);
    program
        .l32r(2, 4)
        .l32r(3, 5)
        .s32i(3, 2, 0x14)
        .s32i(3, 2, 0x58);
    program
        .l32r(2, 0)
        .l32r(7, 1)
        .l32r(3, 2)
        .l32r(4, 3)
        .l32r(8, 6);
    // GPIO0 reads its power-on pull-up, so the poll masks GPIO4 and GPIO21.
    let poll = program.pc();
    program
        .l32i(6, 2, 0x3c)
        .and(6, 6, 8)
        .beqz(6, poll)
        .and(6, 6, 7);
    let skip = program.pc() + 3 + 3;
    program.beqz(6, skip).s32i(3, 4, 0);
    assert_eq!(program.pc(), skip);
    let site = BASE + 0x100;
    program.j(site);
    while program.pc() < site {
        program.raw(&[0]);
    }
    program.raw(&movi_n_a5(1)).raw(&LOOP);
    program.literals[3] = site;
    (program, site)
}

/// The run ahead stores new code over a line no fetch had read and runs it, which moves no
/// version. The rewound chip takes the input that skips the store, so it runs the code the copy
/// holds, at the version the run ahead decoded the new code at.
#[test]
fn a_rewound_chip_runs_the_code_it_holds_where_the_run_ahead_stored_unfetched_code() {
    let (program, site) = stores_when_gpio4_is_high();
    let mut chip = program.chip_on(&[4, 21]);
    assert_eq!(a5_after(&mut chip, 100), 0);
    let copy = chip.clone();
    let version = chip.soc.code.version();
    chip.input(c(100), [(4, true), (21, true)]);
    assert_eq!(a5_after(&mut chip, 300), 2);
    assert_eq!(chip.cores.core(CoreId::Pro).pc(), site + 4);
    assert_eq!(
        chip.soc.code.version(),
        version,
        "the store moved no version"
    );
    chip.copy_from(&copy);
    chip.input(c(100), [(21, true)]);
    assert_eq!(a5_after(&mut chip, 300), 1);
    assert_eq!(chip.cores.core(CoreId::Pro).pc(), site + 4);
}

/// The PC, `a5`, `a6`, `a7` and cycle of the PRO CPU.
fn state(chip: &Esp32s3) -> (u32, [u32; 3], u64) {
    let core = chip.cores.core(CoreId::Pro);
    (core.pc(), [core.a(5), core.a(6), core.a(7)], core.cycle().0)
}

/// Each pass runs the word at `site`, `movi.n a5, 1` or `2`, adds `a5` to `a7`, counts in `a6`,
/// waits, and stores the other word over `site`. So the code moves once a pass and the lines
/// are fetched first again after each move.
fn swaps_its_own_op() -> Program {
    let one = u32::from_le_bytes(movi_n_a5(1));
    let two = u32::from_le_bytes(movi_n_a5(2));
    let mut program = Program::new(&[0, two, one]);
    program
        .l32r(2, 0)
        .l32r(3, 1)
        .l32r(4, 2)
        .movi(6, 0)
        .movi(7, 0)
        .align();
    let site = program.pc();
    program.literals[0] = site;
    program
        .raw(&movi_n_a5(1))
        .add(7, 7, 5)
        .addi(6, 6, 1)
        .delay(8, 30)
        .s32i(3, 2, 0)
        .or(8, 3, 3)
        .or(3, 4, 4)
        .or(4, 8, 8)
        .j(site);
    program
}

/// A run cut into commits, where each commit's copy first runs past the commit, is rewound to
/// the last commit, and runs to the commit, ends each commit where a run with no rewind does.
/// The overshoots vary, so some rewinds cross a move of the code or a line fetched first and
/// some cross neither.
#[test]
fn a_run_rewound_at_any_cut_reads_what_a_run_with_no_rewind_does() {
    let program = swaps_its_own_op();
    let step = 37;
    let commits = 120;
    let mut plain = program.chip_on(&[]);
    let mut want = Vec::new();
    for k in 1..=commits {
        while plain.run_until(c(k * step)).is_some() {}
        want.push(state(&plain));
    }
    assert!(want.last().unwrap().1[1] > 20, "{:?}", want.last());

    let mut committed = program.chip_on(&[]);
    let mut ahead = committed.clone();
    let mut got = Vec::new();
    let mut seed = 0x9e37_79b9_u64;
    for k in 1..=commits {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let past = k * step + seed % (3 * step);
        while ahead.run_until(c(past)).is_some() {}
        ahead.copy_from(&committed);
        while ahead.run_until(c(k * step)).is_some() {}
        got.push(state(&ahead));
        committed.copy_from(&ahead);
    }
    assert_eq!(got, want);
}

/// A loop raises and lowers GPIO21. Its first pass decodes every op, and each later pass runs
/// them from the table, where a store that changes the pad must stop the core before the next
/// op as the fetch does. Every pass shows the same two changes the same number of cycles apart.
#[test]
fn a_pad_change_stops_the_core_on_a_pass_it_runs_from_the_table() {
    let mut program = Program::new(&[GPIO, GPIO21]);
    program.l32r(2, 0).l32r(3, 1).s32i(3, 2, 0x24);
    let top = program.pc();
    program.s32i(3, 2, 0x08).s32i(3, 2, 0x0c).j(top);
    let mut chip = program.chip();
    let mut ticks = Vec::new();
    while let Some(halt) = chip.run_until(c(200)) {
        ticks.push(halt.at());
    }
    assert!(ticks.len() > 20, "{ticks:?}");
    // The output enable, then each pass's raise and lower. The first pass decodes its ops as
    // it runs them, and every later pass runs them from the table.
    let gaps: Vec<u64> = ticks.windows(2).map(|w| w[1].0 - w[0].0).collect();
    for k in 3..gaps.len() {
        assert_eq!(gaps[k], gaps[k - 2], "gap {k} of {gaps:?}");
    }
}
