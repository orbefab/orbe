//! Random programs on two busy cores, which leave the same chip run ahead of each other as in the
//! strict order.
//!
//! The two programs of a seed fight over a few words with loads, stores, spinlocks, atomics and
//! waits. They interrupt each other, some for a moment only, patch a function both call, and read
//! constants and slow memory, and the PRO CPU stalls and resets the APP CPU. A random few of the
//! chip's own parts interrupt them too, and some of those parts write the words they fight over.
//! Each run stops at random cycles, and at some of them goes back to an earlier copy.
//!
//! `ORBE_SEEDS` runs more seeds, and `ORBE_FROM` starts at another one:
//!
//! ```sh
//! ORBE_SEEDS=5000 scripts/queue.sh cargo nextest run -p orbe-espressif random_programs
//! ```

use orbe_xtensa::{Config, Core, Cycle};

use super::Ahead;
use crate::program::Program;
use crate::s3::CoreId;

const RFE: [u8; 3] = [0x00, 0x30, 0x00];
const MEMW: [u8; 3] = [0xc0, 0x20, 0x00];
const WAITI: [u8; 3] = [0x00, 0x70, 0x00];
const SCOMPARE1: u8 = 12;
const INTERRUPT: u8 = 226;
const INTCLEAR: u8 = 227;
const INTENABLE: u8 = 228;
const PS: u8 = 230;
const VECBASE: u8 = 231;
const CCOUNT: u8 = 234;
const CCOMPARE0: u8 = 240;

/// The CPU interrupts the other core's comes in at, one of which follows the line and one its
/// edge, and the one the chip's parts' come in at. All are of level 1.
pub(crate) const OTHER_CORES: [u32; 2] = [LEVEL, EDGE];
pub(crate) const LEVEL: u32 = 1;
pub(crate) const EDGE: u32 = 10;
pub(crate) const PARTS: u32 = 2;

/// GPIO4, which has a net on both chips, and GPIO5, which has none.
const PADS: u32 = 1 << 4 | 1 << 5;

/// Where the locks lie from [`Board::data`], past the words the programs fight over.
const LOCKS: [u8; 2] = [32, 36];

pub(crate) struct Random(u64);

impl Random {
    pub(crate) fn new(seed: u64) -> Random {
        Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }

    pub(crate) fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len() as u64) as usize]
    }

    /// One of the data registers, a3 to a8.
    fn reg(&mut self) -> u8 {
        self.below(6) as u8 + 3
    }
}

/// Where a chip has what the programs use.
pub(crate) struct Board {
    /// The words they fight over.
    pub(crate) data: u32,
    pub(crate) vectors: [u32; 2],
    pub(crate) code: [u32; 2],
    /// The register that interrupts each core, by a store of 1.
    pub(crate) raise: [u32; 2],
    /// The register that stalls the APP CPU, with what stalls it and what lets it go, and the one
    /// that resets it.
    pub(crate) stall: (u32, [u8; 2]),
    pub(crate) reset: (u32, [u8; 2]),
    pub(crate) gpio: u32,
    /// A register they read, which may be one of a part.
    pub(crate) read: u32,
    /// Where both cores store to patch a function, and where they call it.
    pub(crate) patched: [u32; 2],
    /// Words that hold still, and words behind a cache, which may be the same.
    pub(crate) constant: u32,
    pub(crate) slow: [u32; 3],
    /// A word a transfer under way may read.
    pub(crate) sent: u32,
    /// A word for each part, which counts how often a program ran it again.
    pub(crate) counts: u32,
}

/// A part of the chip that acts on its own, and what a program does to run it again and again.
pub(crate) struct Part {
    /// Its word in [`Board::counts`].
    pub(crate) index: u32,
    pub(crate) setup: Vec<(u32, u32)>,
    /// The part is done where this register, under this mask, reads this value.
    pub(crate) done: (u32, u32, u32),
    /// Clears its interrupt and starts it again.
    pub(crate) again: Vec<(u32, u32)>,
}

/// A chip under test, at a crystal cycle.
pub(crate) trait Rig: Clone {
    /// Runs to `cycle`, or to a halt, which it tells of.
    fn run(&mut self, cycle: u64) -> Option<String>;
    /// Everything a later output reads, as text, once `self` took `like`'s bookkeeping.
    fn text(&self, like: &Self) -> String;
    fn go_back(&mut self, to: &Self);
    fn ahead(&mut self) -> &mut Ahead;
    /// The word at `at` in RAM.
    fn word(&self, at: u32) -> u32;
    fn cores(&self) -> [CoreState; 2];
}

/// A core's PC, cycle and address registers.
pub(crate) type CoreState = (u32, Cycle, [u32; 16]);

pub(crate) fn core_state<C: Config>(core: &Core<C>) -> CoreState {
    let registers = std::array::from_fn(|n| core.a(n as u32));
    (core.pc(), core.cycle(), registers)
}

/// The patched function: `addi a3, a3, by`, `nop.n` and `jx a0`, of which the first word moves.
fn patch(by: u32) -> u32 {
    u32::from_le_bytes([0x32, 0xc3, by as u8, 0x3d])
}

pub(crate) fn patched_function() -> Vec<u8> {
    let mut code = patch(1).to_le_bytes().to_vec();
    code.extend([0xf0, 0xa0, 0x00, 0x00]);
    code
}

/// What a core does at every interrupt: takes back the other core's, sets its timer again, adds
/// one to a word both use, and runs again each of `parts` that is done.
pub(crate) fn handler(board: &Board, core: usize, parts: &[Part]) -> Program {
    let mut literals = vec![board.raise[core], board.data];
    for part in parts {
        let (at, mask, value) = part.done;
        literals.extend([at, mask, value]);
        literals.push(board.counts + 4 * part.index);
        literals.extend(part.again.iter().flat_map(|&(at, value)| [at, value]));
    }
    let at = board.vectors[core] + 0x300 - 4 * literals.len() as u32;
    let mut program = Program::at(at, &literals);
    program
        .l32r(12, 0)
        .movi(13, 0)
        .s32i(13, 12, 0)
        .rsr(13, INTERRUPT)
        .wsr(13, INTCLEAR)
        .rsr(13, CCOUNT)
        .addi(13, 13, 113)
        .wsr(13, CCOMPARE0)
        .l32r(12, 1)
        .l32i(13, 12, 8)
        .addi(13, 13, 1)
        .s32i(13, 12, 8);
    let mut literal = 2;
    for part in parts {
        program
            .l32r(12, literal)
            .l32r(15, literal + 1)
            .l32i(13, 12, 0)
            .and(13, 13, 15)
            .l32r(15, literal + 2)
            .xor(13, 13, 15);
        let past = program.pc() + 3 + 12 + 9 * part.again.len() as u32;
        program
            .bnez(13, past)
            .l32r(12, literal + 3)
            .l32i(13, 12, 0)
            .addi(13, 13, 1)
            .s32i(13, 12, 0);
        literal += 4;
        for _ in &part.again {
            program
                .l32r(12, literal)
                .l32r(13, literal + 1)
                .s32i(13, 12, 0);
            literal += 2;
        }
    }
    program.raw(&RFE);
    program
}

/// One random thing a program does. Without `calls` it leaves out what stops a stretch.
fn op(program: &mut Program, random: &mut Random, calls: bool, sends: bool) {
    let (t, s) = (random.reg(), random.reg());
    let word = random.below(6) as u8 * 4;
    let byte = random.below(23) as u8;
    let lock = random.of(&LOCKS);
    match random.below(if calls { 44 } else { 28 }) {
        0..=2 => program.l32i(t, 2, word),
        3 | 4 => program.s32i(t, 2, word),
        5 => program.add(t, s, 3),
        6 => program.addi(t, s, byte as i8),
        7 => program.l8ui(t, 2, byte),
        8 => program.raw(&[t << 4 | 2, 4 << 4 | 2, byte]),
        // An unaligned word, which reaches two words.
        9 => program.raw(&[t << 4 | 2, 2 << 4 | 9, word / 4]),
        10 => program.raw(&[t << 4 | 2, 6 << 4 | 9, word / 4]),
        // A read, then the compare and swap of what it read.
        11 | 12 => program
            .l32i(t, 2, word)
            .wsr(t, SCOMPARE1)
            .addi(t, t, 1)
            .s32c1i(t, 2, word),
        // A spinlock around a sum, with an interrupt now and then.
        13 | 14 => {
            program.movi(10, 0).wsr(10, SCOMPARE1);
            let top = program.pc();
            program.movi(10, 1).s32c1i(10, 2, lock).bnez(10, top);
            program.l32i(t, 2, word).addi(t, t, 1).s32i(t, 2, word);
            program.movi(10, 0).raw(&MEMW).s32i(10, 2, lock)
        }
        // A wait for a lock to be free.
        15 | 16 => {
            let top = program.pc();
            program.raw(&MEMW).l32i(10, 2, lock).bnez(10, top)
        }
        // A wait for the word every interrupt adds one to.
        17 => {
            program.l8ui(t, 2, 8);
            let top = program.pc();
            program.l8ui(10, 2, 8).xor(10, 10, t).beqz(10, top)
        }
        18 => program.rsr(t, CCOUNT),
        19 => {
            let to = program.pc() + 6;
            program.beqz(s, to).addi(t, t, 1)
        }
        20 => program.raw(&MEMW),
        21 => program.delay(10, random.below(9) as u8 + 1),
        // `loop a10` over two ops.
        22 => program
            .movi(10, random.below(5) as u8 + 1)
            .raw(&[0x76, 0x80 | 10, 8 - 2])
            .l32i(t, 2, word)
            .s32i(t, 2, 20),
        // A constant, and slow memory.
        23 | 24 => program.l32r(10, 9).l32i(t, 10, random.below(64) as u8 * 4),
        25 => {
            program
                .l32r(10, 10 + random.below(3) as usize)
                .l32i(t, 10, random.below(64) as u8 * 4)
        }
        // A call of the function both cores patch.
        26 | 27 => program.l32r(10, 6).callx0(10),
        28 => program
            .l32r(10, 5)
            .l32r(t, 7 + random.below(2) as usize)
            .s32i(t, 10, 0),
        29 => {
            program
                .l32r(10, 10 + random.below(3) as usize)
                .s32i(t, 10, random.below(64) as u8 * 4)
        }
        30 | 31 => program.movi(10, 1).s32i(10, 11, 0),
        32 => program.movi(10, PADS as u8).s32i(10, 14, 0x08),
        33 => program.movi(10, PADS as u8).s32i(10, 14, 0x0c),
        // `rsil` to 3, a write, and back to level 0.
        34 => program
            .raw(&[t << 4, 0x63, 0x00])
            .s32i(s, 2, word)
            .movi(10, 0)
            .wsr(10, PS)
            .rsync(),
        35 => program.raw(&WAITI),
        36 => program.l32r(10, 19).l32i(t, 10, 0),
        // A lock let go for a moment, which a waiter must see.
        37 => program
            .movi(10, 1)
            .s32i(10, 2, lock)
            .movi(10, 0)
            .s32i(10, 2, lock)
            .movi(10, 1)
            .s32i(10, 2, lock)
            .movi(10, 0)
            .s32i(10, 2, lock),
        // An unaligned word whose second part is the patched function's start, and a read of its
        // first.
        38 => program
            .l32r(10, 5)
            .addi(10, 10, -2)
            .l32r(t, 14 + random.below(2) as usize)
            .s32i(t, 10, 0),
        39 => program.l32r(10, 5).addi(10, 10, -4).l32i(t, 10, 0),
        // An interrupt for a moment.
        40 | 41 => {
            program.movi(10, 1).movi(t, 0).s32i(10, 11, 0);
            nops(program, random.below(3)).s32i(t, 11, 0)
        }
        // Reads of a register with every interrupt of level 3 and below masked.
        42 => {
            program.raw(&[t << 4, 0x63, 0x00]);
            for _ in 0..4 {
                nops(program, random.below(3)).l32i(s, 14, 0x04);
            }
            program.movi(10, 0).wsr(10, PS).rsync()
        }
        _ if sends => program.l32r(10, 13).s32i(t, 10, 0),
        _ => program.nop(),
    };
}

fn nops(program: &mut Program, n: u64) -> &mut Program {
    (0..n).fold(program, |program, _| program.nop())
}

/// Has the PRO CPU stall the APP CPU for a while, or with `resets` hold it in reset.
fn hold(program: &mut Program, random: &mut Random, board: &Board, resets: bool) {
    let resets = resets && random.below(2) == 0;
    let (literal, [on, off]) = match resets {
        false => (16, board.stall.1),
        true => (17, board.reset.1),
    };
    let t = random.reg();
    program.l32r(10, literal).movi(t, on).s32i(t, 10, 0);
    if resets {
        // The locks it may have held.
        program.movi(t, 0).s32i(t, 2, LOCKS[0]).s32i(t, 2, LOCKS[1]);
    } else {
        program.l32i(t, 2, 0).addi(t, t, 1).s32i(t, 2, 0);
    }
    program.delay(t, random.below(20) as u8 + 1);
    program.movi(t, off).s32i(t, 10, 0);
}

/// One core's program: the setup of its parts, its interrupts, and `body` with the words of
/// [`Board`] at hand.
fn program(board: &Board, core: usize, parts: &[Part], body: impl FnOnce(&mut Program)) -> Program {
    let mut literals = vec![
        board.data,
        board.vectors[core],
        board.raise[1 - core],
        board.gpio,
        PADS,
        board.patched[0],
        board.patched[1],
        patch(1),
        patch(7),
        board.constant,
    ];
    literals.extend(board.slow);
    literals.extend([board.sent, patch(1) << 16 | 0x1234, patch(1) << 16 | 0x5678]);
    literals.extend([board.stall.0, board.reset.0]);
    literals.push(1 << 6 | 1 << PARTS | 1 << OTHER_CORES[0] | 1 << OTHER_CORES[1]);
    literals.push(board.read);
    let first = literals.len();
    for part in parts {
        literals.extend(part.setup.iter().flat_map(|&(at, value)| [at, value]));
    }
    let mut program = Program::at(board.code[core], &literals);
    for literal in (first..literals.len()).step_by(2) {
        program.l32r(2, literal).l32r(3, literal + 1).s32i(3, 2, 0);
    }
    program
        .l32r(2, 1)
        .wsr(2, VECBASE)
        .movi(3, 100)
        .wsr(3, CCOMPARE0)
        .l32r(3, 18)
        .wsr(3, INTENABLE)
        .movi(3, 0)
        .wsr(3, PS)
        .rsync()
        .l32r(2, 0)
        .l32r(11, 2)
        .l32r(14, 3)
        .l32r(5, 4)
        .s32i(5, 14, 0x24);
    body(&mut program);
    assert!(program.image().len() < 0x1000);
    program
}

/// A loop of random ops.
pub(crate) fn random_program(
    board: &Board,
    core: usize,
    parts: &[Part],
    random: &mut Random,
    calls: bool,
) -> Program {
    program(board, core, parts, |program| {
        program.addi(9, 2, 1 + random.below(3) as i8);
        let top = program.pc();
        let sends = random.below(8) == 0;
        let holds = core == 0 && calls;
        let resets = random.below(6) == 0;
        for _ in 0..20 + random.below(60) {
            if holds && random.below(24) == 0 {
                hold(program, random, board, resets);
            } else {
                op(program, random, calls, sends);
            }
        }
        program.j(top);
    })
}

/// Two programs in which `core` waits for a lock that the other lets go of for a moment, every
/// so many cycles as `wait` says.
pub(crate) fn lock_let_go(board: &Board, core: usize, wait: u8) -> [Program; 2] {
    let lock = LOCKS[0];
    [0, 1].map(|id| {
        program(board, id, &[], |program| {
            let top = program.pc();
            if id == core {
                program.l32i(10, 2, lock).nop().nop().bnez(10, top);
                program.addi(3, 3, 1).j(top);
                return;
            }
            program.movi(10, 1).movi(8, 0).s32i(10, 2, lock);
            program.delay(7, wait);
            program.s32i(8, 2, lock).s32i(10, 2, lock);
            program.j(top);
        })
    })
}

/// Two programs in which `core` stores unaligned words whose second part a stretch does not
/// store. The other runs `parts`, and every so many cycles as `wait` says, it reads the first
/// part, moves a pad and interrupts the first core.
pub(crate) fn store_in_parts(board: &Board, core: usize, wait: u8, parts: &[Part]) -> [Program; 2] {
    [0, 1].map(|id| {
        let parts = if id == core { &[] } else { parts };
        program(board, id, parts, |program| {
            let from = if id == core { -2 } else { -4 };
            program.l32r(9, 5).addi(9, 9, from).movi(10, 1);
            program.l32r(6, 6).l32r(8, 14);
            let top = program.pc();
            if id == core {
                // A store to a line counts as one to code only once the line was fetched again.
                program.callx0(6).delay(7, 4).s32i(8, 9, 0).addi(8, 8, 1);
            } else {
                program.delay(7, wait);
                for _ in 0..4 {
                    program.l32i(4, 9, 0).add(3, 3, 4);
                }
                program.s32i(5, 14, 0x08).s32i(5, 14, 0x0c);
                program.s32i(10, 11, 0);
            }
            program.j(top);
        })
    })
}

/// Two programs in which `core` reads a register again and again with its interrupts masked, then
/// takes them. The other interrupts it for a moment, every so many cycles as `wait` says.
pub(crate) fn interrupt_for_a_moment(board: &Board, core: usize, wait: u8) -> [Program; 2] {
    [0, 1].map(|id| {
        program(board, id, &[], |program| {
            program.movi(10, 1).movi(8, 0);
            let top = program.pc();
            if id == core {
                program.raw(&[7 << 4, 0x63, 0x00]);
                // `quou a4, a10, a10`, which takes longer than the other's interrupt.
                program.raw(&[0xa0, 0x4a, 0xc2]).l32i(4, 14, 0x04);
                program.wsr(8, PS).rsync().j(top);
                return;
            }
            program.s32i(10, 11, 0).nop().nop().s32i(8, 11, 0);
            program.delay(7, wait).j(top);
        })
    })
}

/// Goes on at a three-byte op that crosses a word's end. Its fetch after the jump takes a cycle
/// more, so its access comes a cycle after its step starts. Returns where it is.
fn jump_across(program: &mut Program) -> u32 {
    let next = program.pc() + 3;
    let to = if next & 3 < 2 { next + 2 } else { next };
    program.j(to);
    if to != next {
        // `nop.n`.
        program.raw(&[0x3d, 0xf0]);
    }
    to
}

/// Two programs in which `core` waits in a spin for a word that holds, and `parts` interrupt it.
/// The other stores to RAM and reads a register in steps whose access comes a cycle late. `wait`
/// sets how long both loops are.
pub(crate) fn late_accesses(board: &Board, core: usize, wait: u8, parts: &[Part]) -> [Program; 2] {
    let lock = LOCKS[0];
    [0, 1].map(|id| {
        let parts = if id == core { parts } else { &[] };
        program(board, id, parts, |program| {
            if id == core {
                program.movi(10, 1).s32i(10, 2, lock);
                let top = program.pc();
                nops(program.l32i(10, 2, lock), u64::from(wait % 4)).bnez(10, top);
                return;
            }
            program.l32r(9, 19);
            let top = program.pc();
            for n in 0..4 {
                jump_across(program);
                nops(program.s32i(3, 2, 0), n);
                jump_across(program);
                nops(program.l32i(4, 9, 0), n);
            }
            program.delay(7, wait).j(top);
        })
    })
}

/// Compares the chips `make` builds for each wait below 24. From each cycle in `starts` a chip
/// runs ahead to each of `stops`, counted from there, and a little further, with either core
/// first. `words` are those the programs change.
pub(crate) fn compare_stops<R: Rig>(
    words: &[u32],
    starts: impl Iterator<Item = u64> + Clone,
    stops: impl Iterator<Item = u64> + Clone,
    make: impl Fn(u8) -> R,
) {
    const FURTHER: u64 = 20;
    let run = |chip: &mut R, cycle: u64, halts: &mut Vec<String>| {
        halts.extend(std::iter::from_fn(|| chip.run(cycle)));
        let words: Vec<u32> = words.iter().map(|&at| chip.word(at)).collect();
        (chip.cores(), words, halts.clone())
    };
    let last = stops.clone().max().expect("a stop") + FURTHER;
    for wait in 1..24 {
        let mut start = make(wait);
        let mut ahead = start.clone();
        for from in starts.clone() {
            run(&mut start, from, &mut Vec::new());
            let mut strict = start.clone();
            strict.ahead().strict = true;
            let mut halts = Vec::new();
            let want = (0..=last).map(|at| run(&mut strict, from + at, &mut halts));
            let want: Vec<_> = want.collect();
            let fault = halts.iter().find(|halt| halt.starts_with("Fault"));
            assert_eq!(fault, None, "wait {wait}, from {from}");
            for stop in stops.clone() {
                for first in [CoreId::Pro, CoreId::App] {
                    ahead.go_back(&start);
                    ahead.ahead().first = first;
                    let mut halts = Vec::new();
                    for at in [stop, stop + FURTHER] {
                        let got = run(&mut ahead, from + at, &mut halts);
                        assert_eq!(got, want[at as usize], "wait {wait}, from {from}, at {at}");
                    }
                }
            }
        }
    }
}

/// Runs a chip in the strict order and ahead, stopped at the same random cycles, and returns the
/// one that ran ahead with the fault that ended it, if one did.
fn compared<R: Rig>(chip: R, random: &mut Random, through: u64, seed: u64) -> (R, Option<String>) {
    let (mut strict, mut ahead) = (chip.clone(), chip);
    strict.ahead().strict = true;
    let same = |strict: &R, ahead: &R, cycle: u64| {
        let (want, got) = (strict.text(strict), ahead.text(strict));
        if want != got {
            let differs = |(a, b): (u8, u8)| a != b;
            let at = want.bytes().zip(got.bytes()).position(differs).unwrap_or(0);
            let near = at.saturating_sub(300)..at + 60;
            panic!(
                "seed {seed} at cycle {cycle}\nstrict {}\nahead  {}",
                &want[near.clone()],
                &got[near]
            );
        }
    };
    let longest = random.of(&[40, 700, 3000]);
    let looks = random.below(through);
    let (mut cycle, mut looked) = (0, false);
    let mut kept: Option<(R, R, u64)> = None;
    while cycle < through {
        cycle = (cycle + random.below(longest) + 1).min(through);
        loop {
            let halts = [strict.run(cycle), ahead.run(cycle)];
            assert_eq!(halts[0], halts[1], "seed {seed} by cycle {cycle}");
            match &halts[0] {
                None => break,
                Some(halt) if halt.starts_with("Fault") => {
                    same(&strict, &ahead, cycle);
                    return (ahead, halts[0].clone());
                }
                Some(_) => {}
            }
        }
        if !looked && cycle >= looks {
            looked = true;
            same(&strict, &ahead, cycle);
            kept = Some((strict.clone(), ahead.clone(), cycle));
        } else if random.below(8) == 0
            && let Some((was_strict, was_ahead, at)) = kept.take()
        {
            strict.go_back(&was_strict);
            ahead.go_back(&was_ahead);
            strict.ahead().strict = true;
            cycle = at;
        }
    }
    same(&strict, &ahead, cycle);
    (ahead, None)
}

/// Compares the chips `make` builds for each seed. `make` takes whether the programs reach past
/// the memory. Every part with a word in `counts` must have run again in some seed.
pub(crate) fn compare_seeds<R: Rig>(
    seeds: u64,
    counts: &[u32],
    make: impl Fn(&mut Random, bool) -> R,
) {
    let set = |name: &str| std::env::var(name).ok().map(|n| n.parse().unwrap());
    let from = set("ORBE_FROM").unwrap_or(1);
    let seeds = set("ORBE_SEEDS").unwrap_or(seeds);
    let (mut stretches, mut faults) = (0, Vec::new());
    let mut again = vec![0; counts.len()];
    for seed in from..from + seeds {
        let mut random = Random::new(seed);
        let chip = make(&mut random, seed % 2 == 0);
        let (mut ran, fault) = compared(chip, &mut random, 12_000, seed);
        stretches += ran.ahead().stretches;
        for (again, &count) in again.iter_mut().zip(counts) {
            *again += ran.word(count);
        }
        faults.extend(fault.map(|fault| (seed, fault)));
    }
    println!(
        "{seeds} seeds, {stretches} stretches, {} faults, parts {again:?}",
        faults.len()
    );
    assert!(stretches > 20 * seeds, "only {stretches} stretches ran");
    assert!(faults.len() as u64 <= seeds / 8, "{faults:#?}");
    let ran = again.iter().all(|&again| again > 0);
    assert!(ran || seeds < 100, "a part never ran again: {again:?}");
}
