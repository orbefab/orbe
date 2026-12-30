//! The random programs of [`crate::ahead::tests`] on the S3.

use super::*;
use crate::ahead::tests::{Board, EDGE, LEVEL, OTHER_CORES, PARTS, Part, Random, Rig};
use crate::ahead::tests::{
    CoreState, core_state, patched_function, random_program, store_in_parts,
};
use crate::ahead::tests::{
    compare_seeds, compare_stops, handler, interrupt_for_a_moment, late_accesses, lock_let_go,
};
use crate::ahead::{Ahead, Chip};
use crate::s3::events::Peripheral;
use crate::s3::i2c::I2C0;
use crate::s3::soc::{
    AES, GDMA, IO_MUX, LEDC, PCNT, RMT, RSA, SHA, SPI2, SYSTIMER, TIMG1, USB_SERIAL_JTAG,
};
use crate::s3::{aes, ledc, matrix, pcnt, rsa, sha, uart, usb};

const VECTORS: [u32; 2] = [BASE + 0x4000, BASE + 0x5000];
/// The function both cores patch, at the instruction bus and at the data bus.
const PATCHED: u32 = 0x4037_9000;
const PATCHED_DATA: u32 = PATCHED - 0x006f_0000;
const IROM: u32 = 0x4200_0000;
const DROM: u32 = 0x3c00_0000;
/// Page 1 of PSRAM at the instruction bus.
const PSRAM_CODE: u32 = IROM + 0x2_0000;
const UART0: u32 = 0x6000_0000;
const EXTMEM: u32 = 0x600c_4000;

const BOARD: Board = Board {
    data: DATA,
    vectors: VECTORS,
    code: [BASE + 0x100, APP],
    raise: [SYSTEM + 0x30, SYSTEM + 0x34],
    stall: (SYSTEM, [3, 2]),
    reset: (SYSTEM, [6, 2]),
    gpio: GPIO,
    read: GPIO + 0x04,
    patched: [PATCHED_DATA, PATCHED],
    constant: RESET,
    slow: [DATA + 0x400; 3],
    sent: SENT,
    counts: COUNTS,
};

/// Words an SPI transfer sends, and the descriptors of each list.
const SENT: u32 = DATA + 0x140;
const LISTS: u32 = DATA + 0x200;
const COUNTS: u32 = DATA + 0x300;

/// The stores that lay a list of one buffer, for the hardware to take, at `LISTS` + 16 `n`.
fn list(n: u32, buffer: u32, bytes: u32) -> [(u32, u32); 3] {
    let at = LISTS + 16 * n;
    let head = 1 << 31 | 1 << 30 | bytes << 12 | bytes;
    [(at, head), (at + 4, buffer), (at + 8, 0)]
}

/// The store that starts list `n` in GDMA channel `channel`, to a part or from it.
fn link(channel: u32, to: bool, n: u32) -> (u32, u32) {
    let start = (LISTS + 16 * n) & 0xf_ffff;
    let at = GDMA + 0xc0 * channel;
    match to {
        true => (at + 0x80, start | 1 << 21),
        false => (at + 0x20, start | 1 << 22),
    }
}

/// SPI2 sending two words, from the list with `dma` and else from its own registers.
fn spi(dma: bool) -> (Part, u32) {
    let start = [link(0, true, 0), (SPI2, 1 << 23), (SPI2, 1 << 24)];
    let mut setup = list(0, SENT, 8).to_vec();
    setup.extend([
        (GDMA + 0xa8, 0),
        (SPI2 + 0x10, 1 << 27),
        (SPI2 + 0x1c, 63),
        (SPI2 + 0x30, u32::from(dma) << 28),
        (SPI2 + 0xe8, 0x3),
        (SPI2 + 0x34, 1 << 12),
    ]);
    setup.extend(start);
    let mut again = vec![(SPI2 + 0x38, 1 << 12)];
    again.extend(start);
    let part = Part {
        index: Peripheral::Spi as u32,
        setup,
        done: (SPI2 + 0x40, 1 << 12, 1 << 12),
        again,
    };
    (part, matrix::SPI[0])
}

/// I2C0 sending a byte that nothing answers, on GPIO9 and GPIO10, which have no net. `wait` sets
/// how long its bits are.
fn i2c(wait: u32) -> (Part, u32) {
    let start = [
        (I2C0 + 0x1c, wait),
        (I2C0 + 0x04, 0x3 | 1 << 4 | 1 << 5 | 1 << 11),
    ];
    let mut setup = Vec::new();
    for (pad, signal) in [(9, 90), (10, 89)] {
        setup.extend([
            (IO_MUX + 4 + 4 * pad, 1 << 12 | 1 << 9 | 1 << 8),
            (GPIO + 0x74 + 4 * pad, 1 << 2),
            (GPIO + 0x554 + 4 * pad, signal),
            (GPIO + 0x154 + 4 * signal, 1 << 7 | pad),
        ]);
    }
    // The clock, a wait far away, then a start, the byte and a stop.
    setup.extend([
        (I2C0 + 0x54, 1 << 21),
        (I2C0 + 0x0c, 1 << 5 | 20),
        (I2C0 + 0x58, 6 << 11),
        (I2C0 + 0x5c, 1 << 11 | 1),
        (I2C0 + 0x60, 2 << 11),
        (I2C0 + 0x28, 1 << 7),
    ]);
    setup.extend([0x00, 0x38, 0x40, 0x44, 0x48, 0x4c].map(|at| (I2C0 + at, wait / 4)));
    setup.extend([0x30, 0x34].map(|at| (I2C0 + at, wait / 8)));
    setup.extend(start);
    let mut again = vec![(I2C0 + 0x24, 1 << 7)];
    again.extend(start);
    let part = Part {
        index: Peripheral::I2c as u32,
        setup,
        done: (I2C0 + 0x2c, 1 << 7, 1 << 7),
        again,
    };
    (part, matrix::I2C_EXT[0])
}

/// How a program has `peripheral` act on its own, with the interrupt source it raises. A new
/// peripheral does not compile until it has a program here.
fn part(peripheral: Peripheral, random: &mut Random) -> Option<(Part, u32)> {
    let few = random.below(150) as u32 + 40;
    let index = peripheral as u32;
    let (part, source) = match peripheral {
        Peripheral::Systimer => (
            Part {
                index,
                setup: vec![
                    (SYSTIMER + 0x34, 1 << 30 | few),
                    (SYSTIMER, 0x4600_0000 | 1 << 24),
                    (SYSTIMER + 0x50, 1),
                    (SYSTIMER + 0x64, 1),
                ],
                done: (SYSTIMER + 0x70, 1, 1),
                again: vec![(SYSTIMER + 0x6c, 1)],
            },
            matrix::SYSTIMER_TARGET0,
        ),
        Peripheral::Timers => {
            let config = 0x7 << 29 | 2 << 13 | 1 << 10;
            (
                Part {
                    index,
                    setup: vec![(TIMG1 + 0x10, few), (TIMG1 + 0x70, 1), (TIMG1, config)],
                    done: (TIMG1 + 0x78, 1, 1),
                    again: vec![(TIMG1 + 0x7c, 1), (TIMG1, config)],
                },
                53,
            )
        }
        // From its own words without DMA, and else from the list.
        Peripheral::Spi => spi(random.below(4) != 0),
        Peripheral::Usb => {
            let send = [
                (USB_SERIAL_JTAG, 0x55),
                (USB_SERIAL_JTAG + usb::EP1_CONF, 1),
            ];
            let mut setup = vec![(USB_SERIAL_JTAG + 0x10, 1 << 3)];
            setup.extend(send);
            let mut again = vec![(USB_SERIAL_JTAG + 0x14, 1 << 3)];
            again.extend(send);
            let done = (USB_SERIAL_JTAG + 0x0c, 1 << 3, 1 << 3);
            (
                Part {
                    index,
                    setup,
                    done,
                    again,
                },
                usb::SOURCE,
            )
        }
        Peripheral::Rmt => {
            let start = (RMT + 0x20, 1 | 1 << 4 | 1 << 6 | 1 << 8 | 1 << 16);
            (
                Part {
                    index,
                    setup: vec![
                        (RMT + 0xc0, 1 | 1 << 24 | 1 << 26),
                        (RMT + 0x800, few | 1 << 15 | few << 16),
                        (RMT + 0x804, 0),
                        (RMT + 0x78, 1),
                        start,
                    ],
                    done: (RMT + 0x74, 1, 1),
                    again: vec![(RMT + 0x7c, 1), start],
                },
                matrix::RMT,
            )
        }
        Peripheral::Uart => (
            Part {
                index,
                setup: vec![
                    (UART0 + 0x78, 1 << 20 | 1 << 22 | 1 << 24 | 1 << 25),
                    (UART0 + 0x14, 20),
                    (UART0 + 0x48, 256),
                    (UART0 + 0x0c, 1 << 14),
                    (UART0, few),
                ],
                done: (UART0 + 0x08, 1 << 14, 1 << 14),
                again: vec![(UART0 + 0x10, 1 << 14), (UART0, few)],
            },
            uart::SOURCES[0],
        ),
        Peripheral::Ledc => {
            let timer = 5 | (256 + few) << 4;
            (
                Part {
                    index,
                    setup: vec![
                        (LEDC + 0xd0, 1),
                        (LEDC + ledc::INT_ENA, 1),
                        (LEDC + 0xa0, timer),
                        (LEDC + 0xa0, timer | 1 << 25),
                    ],
                    done: (LEDC + 0xc4, 1, 1),
                    again: vec![(LEDC + 0xcc, 1)],
                },
                ledc::SOURCE,
            )
        }
        // Counts what the programs do to GPIO5, and tells of every third rise late.
        Peripheral::Pcnt => (
            Part {
                index,
                setup: vec![
                    (IO_MUX + 4 + 4 * 5, 1 << 12 | 1 << 9),
                    (GPIO + 0x154 + 4 * 33, 1 << 7 | 5),
                    (PCNT, few & 0x1f | 1 << 10 | 1 << 12 | 1 << 18),
                    (PCNT + 0x08, 3 | 0xfffd << 16),
                    (PCNT + pcnt::INT_ENA, 1),
                    (PCNT + 0x60, 0x54),
                ],
                done: (PCNT + 0x44, 1, 1),
                again: vec![(PCNT + 0x4c, 1)],
            },
            pcnt::SOURCE,
        ),
        // Writes the words the programs fight over.
        Peripheral::Aes => {
            // Whose last 16 bytes are those words.
            let blocks = random.below(16) as u32 + 1;
            let at = DATA + 16 - 16 * blocks;
            let mut start = list(1, at, 16 * blocks).to_vec();
            start.extend(list(2, at, 16 * blocks));
            start.extend([link(1, true, 1), link(1, false, 2), (AES + 0x48, 1)]);
            let mut setup = vec![
                (GDMA + 0xc0 + 0x48, aes::PERIPHERAL),
                (GDMA + 0xc0 + 0xa8, aes::PERIPHERAL),
                (AES + 0x90, 1),
                (AES + 0x98, blocks),
                // Without its interrupt nothing but the words it writes tells of its end.
                (AES + aes::INT_ENA, random.below(2) as u32),
            ];
            setup.extend(&start);
            let mut again = vec![(AES + 0xac, 1), (AES + 0xb8, 1)];
            again.extend(&start);
            let done = (AES + 0x4c, 3, 2);
            (
                Part {
                    index,
                    setup,
                    done,
                    again,
                },
                aes::SOURCE,
            )
        }
        Peripheral::Sha => {
            let mut start = list(3, DATA, 64).to_vec();
            start.extend([link(2, true, 3), (SHA + 0x1c, 1)]);
            let mut setup = vec![
                (GDMA + 2 * 0xc0 + 0xa8, sha::PERIPHERAL),
                (SHA, 2),
                (SHA + 0x0c, 1),
                (SHA + sha::INT_ENA, 1),
            ];
            setup.extend(&start);
            let mut again = vec![(SHA + 0x24, 1)];
            again.extend(&start);
            let done = (SHA + 0x18, 1, 0);
            (
                Part {
                    index,
                    setup,
                    done,
                    again,
                },
                sha::SOURCE,
            )
        }
        Peripheral::Rsa => (
            Part {
                index,
                setup: vec![(RSA + 0x804, 1), (RSA + rsa::INT_ENA, 1)],
                done: (RSA + 0x808, 1, 1),
                again: vec![(RSA + 0x81c, 1), (RSA + 0x814, 1)],
            },
            rsa::SOURCE,
        ),
        Peripheral::I2c => return Some(i2c(few)),
        // Its registers take more than a few stores. The Wi-Fi sketches run it.
        Peripheral::Radio => return None,
    };
    Some((part, source))
}

impl Rig for Esp32s3 {
    fn run(&mut self, cycle: u64) -> Option<String> {
        let halt = self.run_until(c(cycle)).map(|halt| format!("{halt:?}"));
        // The strict order takes more slices.
        self.cores.slices_left = 1_000_000;
        halt
    }

    fn text(&self, like: &Self) -> String {
        let mut same = self.clone();
        same.take_bookkeeping(like);
        format!("{same:?}")
    }

    fn go_back(&mut self, to: &Self) {
        self.copy_from(to);
    }

    fn ahead(&mut self) -> &mut Ahead {
        &mut self.cores.ahead
    }

    fn word(&self, at: u32) -> u32 {
        let at = <crate::s3::soc::Soc as Chip>::ram_offset(at, Width::Word);
        self.soc.ram().read(at.unwrap().unwrap(), Width::Word)
    }

    fn cores(&self) -> [CoreState; 2] {
        [CoreId::Pro, CoreId::App].map(|id| core_state(self.cores.core(id)))
    }
}

/// Where the programs run from, and what lies behind [`Board::slow`].
#[derive(Clone, Copy, PartialEq)]
enum From {
    Sram,
    Flash,
    /// Flash, with slow words in PSRAM.
    FlashBesidePsram,
    /// The PRO CPU from PSRAM and the APP CPU from flash, both through the instruction cache.
    Psram,
}

/// The board of programs that run `from`.
fn board(from: From) -> Board {
    let mut board = BOARD;
    match from {
        From::Sram => return board,
        From::Flash | From::FlashBesidePsram => board.code = [IROM + 0x8000, IROM + 0xa000],
        From::Psram => board.code = [PSRAM_CODE, IROM + 0xa000],
    }
    board.constant = DROM + 0x100;
    if from != From::Flash {
        // Three lines that share a set of the data cache.
        board.slow = [0, 1, 2].map(|n| DROM + 0x1_0000 + 0x2000 * n);
    }
    board
}

/// A chip that runs `programs` from where `from` says, the PRO CPU's first. Each core's interrupt
/// from the other comes in at its CPU interrupt in `lines`.
fn chip_of(
    rom: &Program,
    from: From,
    lines: [u32; 2],
    programs: &[Program; 2],
    handlers: &[Program; 2],
) -> Esp32s3 {
    let [pro, app] = programs;
    let mut patched = Program::at(PATCHED, &[]);
    patched.raw(&patched_function());
    // The PRO CPU releases the APP CPU, and goes to its own program.
    let mut boot = Program::new(&[SYSTEM, app.entry(), pro.entry()]);
    boot.l32r(2, 0).l32r(4, 1).release().l32r(5, 2).jx(5);
    let mut more = vec![&handlers[0], &handlers[1], &patched];
    if from == From::Sram {
        more.extend([pro, app]);
    }
    let mut chip = chip(&boot, rom, &more);
    let slow = matches!(from, From::FlashBesidePsram | From::Psram);
    if from != From::Sram {
        let mut flash: Vec<u8> = (0..0x1_0000u32).map(|n| (n * 7) as u8).collect();
        let flashed = |program: &&Program| program.base < PSRAM_CODE;
        for program in programs.iter().filter(flashed) {
            let at = (program.base - IROM) as usize;
            let image = program.image();
            flash[at..at + image.len()].copy_from_slice(&image);
        }
        let map = [(0, 0), (1, 0x8000), (2, 0x8001)];
        chip = psram::setup_chip_with_flash(chip, flash, slow, &map);
    }
    if slow {
        let mut stores = Vec::new();
        psram::push_idf_80m_psram_regs(&mut stores);
        // The caches, and not the clock.
        let mut stores = stores.split_off(2);
        for program in programs.iter().filter(|program| program.base >= PSRAM_CODE) {
            let words = program.image();
            let words = words.chunks(4).map(|bytes| {
                let mut word = [0; 4];
                word[..bytes.len()].copy_from_slice(bytes);
                u32::from_le_bytes(word)
            });
            stores.extend((program.base - IROM + DROM..).step_by(4).zip(words));
        }
        // Every line of the data cache written back.
        stores.push((EXTMEM + crate::s3::psram::EXTMEM_DCACHE_SYNC_CTRL, 1 << 1));
        for (at, value) in stores {
            let stored = chip.soc.bus().store(Cycle(0), at, Width::Word, value);
            assert_eq!(stored, Ok(()), "{at:#x}");
        }
    }
    let registers = [
        (SYSTEM + 0x18, u32::MAX),
        (SYSTEM + 0x1c, 0x64e),
        (SYSTEM + 0x20, 0),
        (SYSTEM + 0x24, 0),
        (SYSTEM + 0x40, 0),
        (INTERRUPT_CORE0 + 4 * 79, lines[0]),
        (INTERRUPT_CORE1 + 4 * 80, lines[1]),
    ];
    for (at, value) in registers {
        chip.soc.restore(at, value);
    }
    chip
}

fn random_chip(rom: &Program, random: &mut Random, calls: bool) -> Esp32s3 {
    let from = random.of(&[
        From::Sram,
        From::Sram,
        From::Flash,
        From::FlashBesidePsram,
        From::Psram,
    ]);
    let mut board = board(from);
    let mut parts: [Vec<Part>; 2] = Default::default();
    let mut routes = Vec::new();
    for peripheral in Peripheral::ALL {
        if random.below(4) == 0
            && let Some((part, source)) = part(peripheral, random)
        {
            let core = random.below(2) as usize;
            board.read = part.done.0;
            parts[core].push(part);
            routes.push([INTERRUPT_CORE0, INTERRUPT_CORE1][core] + 4 * source);
        }
    }
    let programs = [0, 1].map(|id| random_program(&board, id, &parts[id], random, calls));
    let handlers = [0, 1].map(|id| handler(&board, id, &parts[id]));
    let lines = [0, 1].map(|_| random.of(&OTHER_CORES));
    let mut chip = chip_of(rom, from, lines, &programs, &handlers);
    for route in routes {
        chip.soc.restore(route, PARTS);
    }
    chip
}

#[test]
fn random_programs_on_the_s3_run_ahead_as_in_the_strict_order() {
    let rom = boot_rom();
    let run = Peripheral::ALL
        .into_iter()
        .filter(|&part| part != Peripheral::Radio);
    let counts: Vec<u32> = run.map(|part| COUNTS + 4 * part as u32).collect();
    compare_seeds(200, &counts, |random, calls| {
        random_chip(&rom, random, calls)
    });
}

/// Stops the chips `programs` give for each core and wait, as [`compare_stops`] says. The other
/// core's handler runs `part` again, and each core interrupts the other at CPU interrupt `line`.
fn stopped(
    line: u32,
    starts: impl Iterator<Item = u64> + Clone,
    stops: impl Iterator<Item = u64> + Clone,
    part: Option<(Part, u32)>,
    programs: impl Fn(&Board, usize, u8, &[Part]) -> [Program; 2],
) {
    let rom = boot_rom();
    let words = [DATA + 8, DATA + 32, PATCHED_DATA - 4, PATCHED_DATA];
    let (parts, sources): (Vec<Part>, Vec<u32>) = part.into_iter().unzip();
    for core in 0..2 {
        let handlers = [0, 1].map(|id| handler(&BOARD, id, if id == core { &[] } else { &parts }));
        compare_stops(&words, starts.clone(), stops.clone(), |wait| {
            let programs = programs(&BOARD, core, wait, &parts);
            let mut chip = chip_of(&rom, From::Sram, [line; 2], &programs, &handlers);
            for source in &sources {
                let map = [INTERRUPT_CORE1, INTERRUPT_CORE0][core];
                chip.soc.restore(map + 4 * source, PARTS);
            }
            chip
        });
    }
}

/// The lock is free for one cycle, and a run that stops a cycle or two later must not take the
/// waiter for one that never saw it.
#[test]
fn a_core_that_waits_sees_a_lock_let_go_of_and_taken_again() {
    stopped(
        LEVEL,
        std::iter::once(800),
        1..80,
        None,
        |board, core, wait, _| lock_let_go(board, core, wait),
    );
}

/// A core stopped at a register must not have looked at its interrupts before the other core's
/// last steps, which raise one and take it back.
#[test]
fn a_core_that_stops_at_a_register_sees_no_interrupt_taken_back_before() {
    let (starts, stops) = ((800..900).step_by(7), std::iter::once(60));
    stopped(EDGE, starts, stops, None, |board, core, wait, _| {
        interrupt_for_a_moment(board, core, wait)
    });
}

/// An interrupt comes in just before a store of which a stretch had stored the first part. SPI
/// sends from RAM all the while, so the cycle of the last store shows in when a pad moves.
#[test]
fn a_store_that_stops_between_its_parts_leaves_none() {
    let (starts, stops) = ((800..1200).step_by(16), std::iter::once(32));
    stopped(LEVEL, starts, stops, Some(spi(true)), store_in_parts);
}

/// A step that starts a cycle before SPI is done can settle it with its access. A core that waits
/// in a spin sees that as one that polls would.
#[test]
fn a_core_that_waits_sees_what_a_late_access_settles() {
    let (starts, stops) = ((800..2000).step_by(48), std::iter::once(32));
    stopped(
        LEVEL,
        starts,
        stops,
        Some(spi(true)),
        |board, core, wait, parts| late_accesses(board, 1 - core, wait, parts),
    );
}

/// The same with I2C, whose status register the other core reads as a transfer ends.
#[test]
fn a_core_that_waits_sees_a_transfer_that_a_read_of_its_status_ends() {
    let (starts, stops) = ((800..4000).step_by(48), std::iter::once(32));
    stopped(
        LEVEL,
        starts,
        stops,
        Some(i2c(100)),
        |_, core, wait, parts| {
            let read = I2C0 + 0x08;
            late_accesses(&Board { read, ..BOARD }, 1 - core, wait, parts)
        },
    );
}
