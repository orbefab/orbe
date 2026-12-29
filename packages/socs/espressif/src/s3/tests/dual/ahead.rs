//! Two busy cores run ahead of each other as they run in the strict order: random programs
//! that fight over a few words, under timer, SYSTIMER and cross-core interrupts, split at random cycles, leave the same chip at every split.

use super::waiting::arm_alarm;
use super::*;
use crate::s3::soc::SYSTIMER;

const FROM_CPU_LINES: [u32; 2] = [INTERRUPT_CORE0 + 4 * 79, INTERRUPT_CORE1 + 4 * 80];
const RFE: [u8; 3] = [0x00, 0x30, 0x00];
const MEMW: [u8; 3] = [0xc0, 0x20, 0x00];
const SCOMPARE1: u8 = 12;

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }

    /// One of the data registers, a3 to a8.
    fn reg(&mut self) -> u8 {
        self.below(6) as u8 + 3
    }
}

/// Every interrupt: clears its core's `FROM_CPU` and SYSTIMER's alarm 0, arms the timer again, adds one to a shared word.
fn handler(at: u32, own: u32) -> Program {
    let mut program = Program::at(at + 0x300 - 12, &[SYSTEM + own, DATA, SYSTIMER + 0x6c]);
    program
        .l32r(12, 0)
        .movi(13, 0)
        .s32i(13, 12, 0)
        .l32r(12, 2)
        .movi(13, 1)
        .s32i(13, 12, 0)
        .rsr(13, CCOUNT)
        .addi(13, 13, 113)
        .wsr(13, CCOMPARE0)
        .l32r(12, 1)
        .l32i(13, 12, 8)
        .addi(13, 13, 1)
        .s32i(13, 12, 8)
        .raw(&RFE);
    program
}

/// A loop of `ops` random ops for one core. `busy` leaves out what the strict order must run.
fn body(program: &mut Program, random: &mut Random, ops: usize, busy: bool, other: u8) {
    let top = program.pc();
    for _ in 0..ops {
        let (t, s) = (random.reg(), random.reg());
        let word = random.below(6) as u8 * 4;
        let byte = random.below(23) as u8;
        match random.below(if busy { 19 } else { 26 }) {
            0..=2 => program.l32i(t, 2, word),
            3..=4 => program.s32i(t, 2, word),
            5 => program.add(t, s, 3),
            6 => program.addi(t, s, byte as i8),
            7 => program.raw(&[t << 4 | 2, 2, byte]),
            8 => program.raw(&[t << 4 | 2, 4 << 4 | 2, byte]),
            // An unaligned word, which reaches two words.
            9 => program.raw(&[t << 4 | 2, 2 << 4 | 9, word / 4]),
            10 => program.raw(&[t << 4 | 2, 6 << 4 | 9, word / 4]),
            // A read, then the compare and swap of what it read.
            11 | 12 => program
                .l32i(t, 2, word)
                .wsr(t, SCOMPARE1)
                .addi(t, t, 1)
                .rri8(14, t, 2, word),
            13 => program.rsr(t, CCOUNT),
            14 => {
                let to = program.pc() + 6;
                program.beqz(s, to)
            }
            15 => program.raw(&MEMW),
            16 => program.delay(10, random.below(9) as u8 + 1),
            // `loop a10` over two ops.
            17 => program
                .movi(10, random.below(5) as u8 + 1)
                .raw(&[0x76, 0x80 | 10, 8 - 2])
                .l32i(t, 2, word)
                .s32i(t, 2, 20),
            // Words of its own.
            18 => program.s32i(t, 2, 64 + other).l32i(s, 2, 64 + other),
            19 => program.s32i(t, 11, other),
            20 => program.s32i(5, 14, 0x08),
            21 => program.s32i(5, 14, 0x0c),
            // `rsil` to 3, a write, and back to level 0.
            22 => program
                .raw(&[t << 4, 0x63, 0x00])
                .s32i(s, 2, word)
                .movi(10, 0)
                .wsr(10, PS)
                .rsync(),
            23 => program.raw(&WAITI),
            24 => program.l32i(t, 14, 0x04),
            _ => program.nop(),
        };
    }
    program.j(top);
}

fn program(at: u32, core: usize, random: &mut Random, busy: bool) -> Program {
    let vectors = [PRO_VECTORS, APP_VECTORS][core];
    let mut program = Program::at(
        at,
        &[
            DATA,
            SYSTEM,
            GPIO,
            vectors,
            FROM_CPU_LINES[core],
            APP + 28,
            GPIO4,
        ],
    );
    program.l32r(2, 4).movi(3, 2).s32i(3, 2, 0);
    if core == 0 {
        program.l32r(2, 1).l32r(4, 5).release();
    }
    program
        .l32r(2, 3)
        .wsr(2, VECBASE)
        .movi(3, 100)
        .wsr(3, CCOMPARE0)
        .movi(3, 1 << 6 | 1 << 2 | 1 << 1)
        .wsr(3, INTENABLE)
        .movi(3, 0)
        .wsr(3, PS)
        .rsync()
        .l32r(2, 0)
        .addi(9, 2, 1 + random.below(3) as i8)
        .l32r(11, 1)
        .l32r(14, 2)
        .l32r(5, 6)
        .s32i(5, 14, 0x24);
    let ops = 20 + random.below(60) as usize;
    // The store that interrupts the other core.
    body(&mut program, random, ops, busy, [0x34, 0x30][core]);
    program
}

fn text(chip: &Esp32s3) -> String {
    // The two differ in the flag this test sets.
    format!("{chip:?}").replace("strict: true", "strict: false")
}

/// Runs `make`'s chip in the strict order and ahead, split at the same random cycles. Returns
/// how many stretches the second one ran.
fn compared(make: impl Fn() -> Esp32s3, random: &mut Random, through: u64, seed: u64) -> u64 {
    let (mut strict, mut ahead) = (make(), make());
    strict.cores.strict = true;
    let longest = [40, 700, 3000][random.below(3) as usize];
    let mut limit = 0;
    while limit < through {
        limit += random.below(longest) + 1;
        loop {
            let halts = [strict.run_until(c(limit)), ahead.run_until(c(limit))];
            assert_eq!(halts[0], halts[1], "seed {seed} by cycle {limit}");
            if halts[0].is_none() {
                break;
            }
        }
        // The strict order takes more slices.
        strict.cores.slices_left = 1_000_000;
        ahead.cores.slices_left = 1_000_000;
        let mut same = ahead.clone();
        same.take_bookkeeping(&strict);
        let (want, got) = (text(&strict), text(&same));
        if want != got {
            let at = want
                .bytes()
                .zip(got.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or(0);
            let near = at.saturating_sub(300)..at + 60;
            panic!(
                "seed {seed} at cycle {limit}\nstrict {}\nahead  {}",
                &want[near.clone()],
                &got[near]
            );
        }
    }
    assert!(ahead.ended == strict.ended);
    ahead.cores.ahead.stretches
}

#[test]
fn random_programs_on_two_busy_cores_run_ahead_as_in_the_strict_order() {
    let rom = boot_rom();
    let seeds: u64 = std::env::var("ORBE_SEEDS").map_or(60, |n| n.parse().unwrap());
    let from: u64 = std::env::var("ORBE_FROM").map_or(1, |n| n.parse().unwrap());
    let mut stretches = 0;
    for seed in from..from + seeds {
        let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let busy = seed % 2 == 0;
        let pro = program(BASE, 0, &mut random, busy);
        let app = program(APP, 1, &mut random, busy);
        assert!(pro.image().len() < 0x1000 && app.image().len() < 0x1000);
        let handlers = [handler(PRO_VECTORS, 0x30), handler(APP_VECTORS, 0x34)];
        let alarmed = [CoreId::Pro, CoreId::App][random.below(2) as usize];
        let period = random.below(150) as u32 + 40;
        let make = || {
            let mut chip = chip(&pro, &rom, &[&app, &handlers[0], &handlers[1]]);
            arm_alarm(&mut chip, alarmed, 0, period);
            chip
        };
        stretches += compared(make, &mut random, 20_000, seed);
    }
    assert!(stretches > 50 * seeds, "only {stretches} stretches ran");
}
