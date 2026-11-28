//! A core that spins on a flag in SRAM while the other runs: it leaves the spin at the cycle
//! and on the op it leaves it at when it runs every pass. The same program with its flag in RTC
//! fast memory, which `Bus::ram_word` does not give, runs every pass, so it is the reference.
//! The spin there takes a slice for each step of the two cores. In SRAM it takes a few.

use super::*;
use crate::s3::soc::RTC_FAST;

const MEMW: [u8; 3] = [0xc0, 0x20, 0x00];
const EPC1: u8 = 177;
const FROM_CPU_1: u32 = 80;
/// Where the APP CPU writes what it saw.
const OUT: u32 = DATA + 0x100;

/// The PRO CPU's delay before it acts, in passes of a two-op loop.
const PASSES: u8 = 250;
/// How many delays it runs.
const DELAYS: u8 = 20;

impl Program {
    /// `n` delays of [`PASSES`] passes each, counted down in a10.
    fn long_delay(&mut self, n: u8) -> &mut Program {
        self.movi(10, n);
        let top = self.pc();
        self.delay(9, PASSES).addi(10, 10, -1).bnez(10, top)
    }
}

/// The APP CPU spins on the word at `flag` with `memw; l32i; and; beqz`, so a6 is written twice
/// in a pass. Once the word's bit 0 is set it stores `CCOUNT` to `OUT`. With `interrupt` set it
/// enables `FROM_CPU_1` on its interrupt 2 first, and its handler stores `EPC1` and `CCOUNT` to
/// `OUT + 4` and `OUT + 8`. Returns the program and the spin's head.
fn spinner(flag: u32, interrupt: bool) -> (Program, u32) {
    let mut app = Program::at(
        APP,
        &[flag, OUT, INTERRUPT_CORE1 + 4 * FROM_CPU_1, APP_VECTORS],
    );
    app.l32r(5, 0).l32r(2, 1).movi(8, 1);
    if interrupt {
        app.l32r(3, 2)
            .movi(4, 2)
            .s32i(4, 3, 0)
            .l32r(3, 3)
            .wsr(3, VECBASE)
            .movi(3, 4)
            .wsr(3, INTENABLE)
            .movi(3, 0)
            .wsr(3, PS)
            .rsync();
    }
    let head = app.pc();
    app.raw(&MEMW)
        .l32i(6, 5, 0)
        .and(6, 6, 8)
        .beqz(6, head)
        .rsr(7, CCOUNT)
        .s32i(7, 2, 0)
        .raw(&LOOP);
    (app, head)
}

/// The handler of the APP CPU's interrupt 2.
fn handler() -> Program {
    let mut handler = Program::at(APP_VECTORS + 0x300 - 4, &[OUT]);
    handler
        .l32r(2, 0)
        .rsr(3, EPC1)
        .s32i(3, 2, 4)
        .rsr(3, CCOUNT)
        .s32i(3, 2, 8)
        .raw(&LOOP);
    handler
}

/// The PRO CPU releases the APP CPU into `app`, runs [`DELAYS`] delays, and stores 1 to `flag`,
/// or to `FROM_CPU_1` with `interrupt` set, then stores 1 to `flag` after a few more ops.
fn releaser(app: &Program, flag: u32, interrupt: bool) -> Program {
    let mut pro = Program::new(&[SYSTEM, app.entry(), flag]);
    pro.l32r(2, 0)
        .l32r(4, 1)
        .l32r(5, 2)
        .release()
        .long_delay(DELAYS)
        .movi(3, 1);
    if interrupt {
        pro.s32i(3, 2, 0x34).nop().nop();
    }
    pro.s32i(3, 5, 0).raw(&LOOP);
    pro
}

/// What the APP CPU wrote, its PC, cycle and registers, and the halts.
type Seen = ([u32; 3], Vec<u64>, Vec<Halt>);

/// What a run through `through` crystal cycles in runs `step` apart, with `slices` slices to run
/// in, leaves when the APP CPU spins on `read` and the PRO CPU stores to `write`. The registers
/// are a2 to a8 but a5, which holds the flag's address.
fn seen_pair(read: u32, write: u32, interrupt: bool, through: u64, step: u64, slices: u64) -> Seen {
    let (app, _) = spinner(read, interrupt);
    let pro = releaser(&app, write, interrupt);
    let mut chip = chip(&pro, &boot_rom(), &[&app, &handler()]);
    chip.cores.slices_left = slices;
    let mut halts = Vec::new();
    let mut limit = 0;
    while limit < through {
        limit = (limit + step).min(through);
        while let Some(halt) = chip.run_until(c(limit)) {
            halts.push(halt);
        }
    }
    let out = [0, 4, 8].map(|k| chip.load_word(OUT + k).unwrap());
    let core = chip.cores.core(CoreId::App);
    let mut state = vec![u64::from(core.pc()), core.cycle().0];
    state.extend([2, 3, 4, 6, 7, 8].map(|n| u64::from(core.a(n))));
    (out, state, halts)
}

/// What a run through `through` crystal cycles in runs `step` apart, with `slices` slices to run
/// in, leaves. The registers are a2 to a8 but a5, which holds the flag's address.
fn seen(flag: u32, interrupt: bool, through: u64, step: u64, slices: u64) -> Seen {
    seen_pair(flag, flag, interrupt, through, step, slices)
}

const THROUGH: u64 = 30_000;
/// Enough slices for a spin that parks, and far too few for one that runs each pass.
const FEW: u64 = 400;
const MANY: u64 = 1_000_000;
const FLAG_DRAM: u32 = OUT + 0x40;
const FLAG_IRAM: u32 = RAM[0].start + (FLAG_DRAM - RAM[1].start + RAM[1].offset);

/// The PRO CPU sets the flag about 25,000 cycles in. The APP CPU leaves its spin on the SRAM
/// flag at the `CCOUNT` it leaves the one on the RTC flag at, stands at the same PC and cycle
/// with the same registers, and takes a few hundred slices for it, however the run splits.
#[test]
fn a_spin_on_an_sram_flag_ends_at_the_store_that_sets_it() {
    let sram = seen(OUT + 0x40, false, THROUGH, THROUGH, FEW);
    let rtc = seen(RTC_FAST.start, false, THROUGH, THROUGH, MANY);
    assert_eq!(sram, rtc);
    let [left, ..] = sram.0;
    assert!((20_000..THROUGH as u32).contains(&left), "left at {left}");
    for step in [1, 7, 1000] {
        assert_eq!(
            seen(OUT + 0x40, false, THROUGH, step, MANY),
            sram,
            "runs {step} apart"
        );
    }
}

/// The PRO CPU's store to `FROM_CPU_1` interrupts the spinning APP CPU, whose handler sees the
/// `EPC1` and `CCOUNT` it sees when the spin runs each pass. The flag the PRO CPU sets next
/// leaves the spin before it is taken back to, since the handler does not return.
#[test]
fn an_interrupt_ends_a_spin_on_an_sram_flag_on_the_op_it_falls_on() {
    let sram = seen(OUT + 0x40, true, THROUGH, THROUGH, FEW);
    let rtc = seen(RTC_FAST.start, true, THROUGH, THROUGH, MANY);
    assert_eq!(sram, rtc);
    let [left, epc1, taken] = sram.0;
    assert_eq!(left, 0, "the spin ended in the handler");
    let (_, head) = spinner(OUT + 0x40, true);
    assert!((head..head + 12).contains(&epc1), "EPC1 {epc1:#x}");
    assert!(
        (20_000..THROUGH as u32).contains(&taken),
        "taken at {taken}"
    );
    for step in [1, 7, 1000] {
        assert_eq!(
            seen(OUT + 0x40, true, THROUGH, step, MANY),
            sram,
            "runs {step} apart"
        );
    }
}

/// The APP CPU spins on a DRAM address while the PRO CPU sets the same SRAM word through its
/// IRAM alias. It wakes at the same cycle and state as when parking is impossible.
#[test]
fn a_spin_on_dram_wakes_on_a_store_through_its_iram_alias() {
    let sram = seen_pair(FLAG_DRAM, FLAG_IRAM, false, THROUGH, THROUGH, FEW);
    let rtc = seen(RTC_FAST.start, false, THROUGH, THROUGH, MANY);
    assert_eq!(sram, rtc);
    let [left, ..] = sram.0;
    assert!((20_000..THROUGH as u32).contains(&left), "left at {left}");
    for step in [1, 7, 1000] {
        assert_eq!(
            seen_pair(FLAG_DRAM, FLAG_IRAM, false, THROUGH, step, MANY),
            sram,
            "runs {step} apart"
        );
    }
}

/// The APP CPU spins on an IRAM address while the PRO CPU sets the same SRAM word through its
/// DRAM alias. It wakes at the same cycle and state as when parking is impossible.
#[test]
fn a_spin_on_iram_wakes_on_a_store_through_its_dram_alias() {
    let sram = seen_pair(FLAG_IRAM, FLAG_DRAM, false, THROUGH, THROUGH, FEW);
    let rtc = seen(RTC_FAST.start, false, THROUGH, THROUGH, MANY);
    assert_eq!(sram, rtc);
    let [left, ..] = sram.0;
    assert!((20_000..THROUGH as u32).contains(&left), "left at {left}");
    for step in [1, 7, 1000] {
        assert_eq!(
            seen_pair(FLAG_IRAM, FLAG_DRAM, false, THROUGH, step, MANY),
            sram,
            "runs {step} apart"
        );
    }
}
