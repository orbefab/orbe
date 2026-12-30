//! The random programs of [`crate::ahead::tests`] on the classic chip, whose model has no cache
//! that takes time.

use super::super::matrix::{self, Levels};
use super::super::{flash, i2c, ledc, pcnt, pins, rmt, rsa, spi, timers, uart};
use super::*;
use crate::ahead::Ahead;
use crate::ahead::tests::{
    Board, LEVEL, OTHER_CORES, PARTS, Part, Rig, compare_seeds, compare_stops, handler,
    late_accesses, random_program,
};
use crate::ahead::tests::{CoreState, Random, core_state, patched_function};
use crate::program::Program;

const DPORT: u32 = 0x3ff0_0000;
const RTC: u32 = 0x3ff4_8000;
const RESET: u32 = 0x4000_0400;
const DATA: u32 = 0x3ffb_0000;
const IRAM: u32 = 0x4008_0000;
const PATCHED: u32 = IRAM + 0x1_0000;
/// The bytes an SPI transfer sends, and the lists of its two ways.
const SENT: u32 = DATA + 0x140;
const LISTS: u32 = DATA + 0x200;
const COUNTS: u32 = DATA + 0x300;

const BOARD: Board = Board {
    data: DATA,
    vectors: [IRAM + 0x4000, IRAM + 0x5000],
    code: [IRAM + 0x1000, IRAM + 0x2000],
    raise: [DPORT + 0xdc, DPORT + 0xe0],
    stall: (DPORT + 0x34, [1, 0]),
    reset: (DPORT + 0x2c, [1, 0]),
    gpio: pins::GPIO,
    read: pins::GPIO + 0x04,
    patched: [PATCHED; 2],
    constant: RESET,
    slow: [DATA + 0x400; 3],
    sent: SENT,
    counts: COUNTS,
};

/// How a program has each part with an interrupt line act on its own, with the source it raises.
/// A new line does not compile until its part has a program here.
fn parts(random: &mut Random) -> Vec<(Part, u32)> {
    let Levels {
        timers: _,
        gpio: _,
        uarts: _,
        ledc: _,
        rtc: _,
        rmt: _,
        pcnt: _,
        // The controllers of I2C and SPI and the RSA block. The Wi-Fi sketches run the radio.
        others: _,
    } = Levels::default();
    let few = random.below(150) as u32 + 40;
    let timer = timers::BASES[0];
    let config = 0x7 << 29 | 2 << 13 | 1 << 11 | 1 << 10;
    let timers = Part {
        index: 0,
        setup: vec![(timer + 0x10, few), (timer + 0x98, 1), (timer, config)],
        done: (timer + 0xa0, 1, 1),
        again: vec![(timer + 0xa4, 1), (timer, config)],
    };
    // Tells of each rise the programs give GPIO4.
    let gpio = Part {
        index: 1,
        setup: vec![
            (pins::IO_MUX + 0x48, 2 << 12 | 1 << 9),
            (pins::GPIO + 0x98, 1 << 7 | 0x5 << 13),
        ],
        done: (pins::GPIO + 0x44, 1 << 4, 1 << 4),
        again: vec![(pins::GPIO + 0x4c, 1 << 4)],
    };
    let uart = uart::BASES[1];
    let uarts = Part {
        index: 2,
        setup: vec![(uart + 0x14, 20), (uart + 0x0c, 1 << 14), (uart, few)],
        done: (uart + 0x08, 1 << 14, 1 << 14),
        again: vec![(uart + 0x10, 1 << 14), (uart, few)],
    };
    let ledc = Part {
        index: 3,
        setup: vec![
            (ledc::BASE + 0x188, 1),
            (ledc::BASE + 0x140, 1 << 25 | (256 + few) << 5 | 5),
        ],
        done: (ledc::BASE + 0x184, 1, 1),
        again: vec![(ledc::BASE + 0x18c, 1)],
    };
    // The RTC's watchdog, whose first stage interrupts.
    let key = (RTC + 0xa4, 0x50d8_3aa1);
    let rtc = Part {
        index: 4,
        setup: vec![
            key,
            (RTC + 0x90, 2),
            (RTC + 0x94, 100_000),
            (RTC + 0x3c, 1 << 3),
            (RTC + 0x8c, 1 << 31 | 1 << 28 | 1 << 17),
        ],
        done: (RTC + 0x44, 1 << 3, 1 << 3),
        again: vec![(RTC + 0x48, 1 << 3), key, (RTC + 0xa0, 1 << 31)],
    };
    let start = (rmt::BASE + 0x24, 1 | 1 << 3 | 1 << 17);
    let rmt = Part {
        index: 5,
        setup: vec![
            (rmt::BASE + 0xf0, 1),
            (rmt::BASE + 0x20, 1 << 24 | 1),
            (rmt::BASE + 0x800, few | 1 << 15 | few << 16),
            (rmt::BASE + 0x804, 0),
            (rmt::BASE + 0xa8, 1),
            start,
        ],
        done: (rmt::BASE + 0xa4, 1, 1),
        again: vec![(rmt::BASE + 0xac, 1), start],
    };
    // Counts the rises the programs give GPIO4, and tells of every third late.
    let pcnt = Part {
        index: 6,
        setup: vec![
            (pins::IO_MUX + 0x48, 2 << 12 | 1 << 9),
            (pins::GPIO + 0x130 + 4 * 39, 1 << 7 | 4),
            (pcnt::BASE, few & 0x1f | 1 << 10 | 1 << 12 | 1 << 18),
            (pcnt::BASE + 0x08, 3 | 0xfffd << 16),
            (pcnt::BASE + 0x88, 1),
            (pcnt::BASE + 0xb0, 0x5554),
        ],
        done: (pcnt::BASE + 0x84, 1, 1),
        again: vec![(pcnt::BASE + 0x8c, 1)],
    };
    // Sends a byte on two open-drain pads with their pull-ups on, GPIO18 and GPIO19.
    let bus = i2c::BASES[0];
    let start = [(bus + 0x1c, few), (bus + 0x04, 0x3 | 1 << 4 | 1 << 5)];
    let mut setup = vec![
        (pins::IO_MUX + 0x70, 2 << 12 | 1 << 9 | 1 << 8),
        (pins::IO_MUX + 0x74, 2 << 12 | 1 << 9 | 1 << 8),
        (pins::GPIO + 0x88 + 4 * 18, 1 << 2),
        (pins::GPIO + 0x88 + 4 * 19, 1 << 2),
        (pins::GPIO + 0x530 + 4 * 18, 29),
        (pins::GPIO + 0x530 + 4 * 19, 30),
        (pins::GPIO + 0x24, 1 << 18 | 1 << 19),
        (pins::GPIO + 0x130 + 4 * 29, 1 << 7 | 18),
        (pins::GPIO + 0x130 + 4 * 30, 1 << 7 | 19),
        (bus + 0x0c, 0xf_ffff),
        (bus + 0x58, 0),
        (bus + 0x5c, 1 << 11 | 1),
        (bus + 0x60, 3 << 11),
        (bus + 0x28, 1 << 7),
    ];
    setup.extend([0x00, 0x38, 0x40, 0x44, 0x48, 0x4c].map(|wait| (bus + wait, 12)));
    setup.extend(start);
    let mut again = vec![(bus + 0x24, 1 << 7)];
    again.extend(start);
    let i2c = Part {
        index: 7,
        setup,
        done: (bus + 0x2c, 1 << 7, 1 << 7),
        again,
    };
    // Sends 16 bytes, and writes the 16 it reads over the words the programs fight over.
    let bus = spi::BASES[0];
    let head = 1 << 31 | 1 << 30 | 16 << 12 | 16;
    let [sends, takes] = [LISTS, LISTS + 16];
    let start = [
        (bus + 0x38, 1 << 9),
        (sends, head),
        (takes, head),
        (bus + 0x104, sends & 0xf_ffff | 1 << 29),
        (bus + 0x108, takes & 0xf_ffff | 1 << 29),
        (bus, 1 << 18),
    ];
    let mut setup = vec![
        (sends + 4, SENT),
        (sends + 8, 0),
        (takes + 4, DATA),
        (takes + 8, 0),
        (bus + 0x18, 1 << 31),
        (bus + 0x1c, 1 << 28 | 1 << 27 | 1),
        (bus + 0x28, 127),
        (bus + 0x2c, 127),
    ];
    setup.extend(start);
    let spi = Part {
        index: 8,
        setup,
        done: (bus + 0x38, 1 << 4, 1 << 4),
        again: start.to_vec(),
    };
    let start = (rsa::BASE + 0x810, 1);
    let rsa = Part {
        index: 9,
        setup: vec![(rsa::BASE + 0x80c, 9)],
        done: (rsa::BASE + 0x818, 1, 1),
        again: vec![(rsa::BASE + 0x814, 1), start],
    };
    vec![
        (timers, 14),
        (gpio, 22),
        (uarts, 35),
        (ledc, 43),
        (rtc, 46),
        (rmt, 47),
        (pcnt, 48),
        (i2c, matrix::I2C),
        (spi, matrix::SPI),
        (rsa, rsa::SOURCE),
    ]
}

impl Rig for Esp32 {
    fn run(&mut self, cycle: u64) -> Option<String> {
        let halt = self.run_until(Tick(12 * cycle))?;
        Some(format!("{halt:?}"))
    }

    fn text(&self, like: &Self) -> String {
        let mut same = self.clone();
        same.take_bookkeeping(like);
        // Where the last poll before a fault was, which nothing reads after one.
        if self.fault.is_some() {
            same.soc.parts = like.soc.parts;
        }
        format!("{same:?}")
    }

    fn go_back(&mut self, to: &Self) {
        self.copy_from(to);
    }

    fn ahead(&mut self) -> &mut Ahead {
        &mut self.cores.ahead
    }

    fn word(&self, at: u32) -> u32 {
        word(self, at)
    }

    fn cores(&self) -> [CoreState; 2] {
        [CoreId::Pro, CoreId::App].map(|id| core_state(self.cores.core(id)))
    }
}

/// What both CPUs run from reset: the PRO CPU starts the APP CPU, and each goes to its program.
fn reset_code(pro: &Program, app: &Program) -> Vec<u8> {
    let literals = [DPORT, pro.entry(), app.entry()];
    let past = 4 * literals.len() as u32;
    let mut words = vec![0x06 | past << 6];
    words.extend(literals);
    let mut code = Program::at(RESET, &words);
    // Bit 1 of `PRID` is set on the APP CPU alone.
    code.rsr(2, 235).movi(3, 2).and(2, 2, 3);
    let to = code.pc() + 3 + 21;
    code.bnez(2, to)
        .l32r(4, 1)
        .movi(5, 1)
        .s32i(5, 4, 0x30)
        .movi(5, 0)
        .s32i(5, 4, 0x2c)
        .l32r(6, 2)
        .jx(6);
    assert_eq!(code.pc(), to);
    code.l32r(6, 3).jx(6);
    code.image()
}

/// A chip that runs `programs`, the PRO CPU's first, from SRAM or from flash. Each core's interrupt
/// from the other comes in at its CPU interrupt in `lines`, and `routes` are stores of the rest.
fn chip_of(
    programs: &[Program; 2],
    handlers: &[Program; 2],
    lines: [u32; 2],
    routes: Vec<(u32, u32)>,
) -> Esp32 {
    let [pro, app] = programs;
    let mut bytes: Vec<u8> = (0..1u32 << 22).map(|n| (n * 7) as u8).collect();
    let mut patched = Program::at(PATCHED, &[]);
    patched.raw(&patched_function());
    let mut images = vec![&patched, &handlers[0], &handlers[1]];
    if pro.base >= flash::CODE.start {
        for program in [pro, app] {
            let at = (program.base & 0xffff) as usize;
            let image = program.image();
            bytes[at..at + image.len()].copy_from_slice(&image);
        }
    } else {
        images.extend([pro, app]);
    }
    let rom = Rom::with_reset_code(&reset_code(pro, app));
    let flash = Flash::new(bytes.into()).unwrap();
    let mut soc = Soc::new(rom, flash, Revision::V3, &[4]);
    for program in images {
        for (at, byte) in (program.base..).zip(program.image()) {
            let place = memory::place(at).unwrap();
            soc.memory.write(place, Width::Byte, byte.into());
        }
    }
    let mut stores = vec![
        (DPORT + 0xc0, u32::MAX),
        (DPORT + 0xc4, 0),
        (DPORT + 0x1c, 7),
        (DPORT + 0x20, 0),
        (DPORT + 0x5a8, 1 << 2),
        (DPORT + 0x104 + 4 * 24, lines[0]),
        (DPORT + 0x218 + 4 * 25, lines[1]),
        // Each CPU's cache on, with its window to code and to data open.
        (DPORT + 0x40, 1 << 3),
        (DPORT + 0x44, 0),
        (DPORT + 0x58, 1 << 3),
        (DPORT + 0x5c, 0),
    ];
    for core in 0..2 {
        // Page 0 of the flash at the start of each window.
        stores.extend([0, 77].map(|entry| (flash::TABLES.start + 0x2000 * core + 4 * entry, 0)));
    }
    stores.extend(routes);
    let step = Step {
        core: CoreId::Pro,
        start: Cycle(0),
        other_sleeps: false,
        other_wakes: Cycle(u64::MAX),
        watched: None,
    };
    for (at, value) in stores {
        let stored = CoreBus::new(&mut soc, step).store(Cycle(0), at, Width::Word, value);
        assert_eq!(stored, Ok(()), "{at:#x}: {:?}", soc.fault);
    }
    (soc.steer, soc.asks) = (false, false);
    Esp32::from_soc(soc)
}

/// A chip that runs random programs from SRAM or from flash.
fn random_chip(random: &mut Random, calls: bool) -> Esp32 {
    let mut board = BOARD;
    if random.below(2) == 0 {
        board.code = [flash::CODE.start + 0x8000, flash::CODE.start + 0xa000];
        board.constant = flash::DATA.start + 0x100;
    }
    let mut taken: [Vec<Part>; 2] = Default::default();
    let mut routes = Vec::new();
    for (part, source) in parts(random) {
        if random.below(4) == 0 {
            let core = random.below(2) as usize;
            board.read = part.done.0;
            taken[core].push(part);
            routes.push((DPORT + [0x104, 0x218][core] + 4 * source, PARTS));
        }
    }
    let programs = [0, 1].map(|core| random_program(&board, core, &taken[core], random, calls));
    let handlers = [0, 1].map(|core| handler(&board, core, &taken[core]));
    let lines = [0, 1].map(|_| random.of(&OTHER_CORES));
    chip_of(&programs, &handlers, lines, routes)
}

#[test]
fn random_programs_on_the_classic_esp32_run_ahead_as_in_the_strict_order() {
    let counts: Vec<u32> = (0..10).map(|n| COUNTS + 4 * n).collect();
    compare_seeds(200, &counts, random_chip);
}

/// A step that starts a cycle before a timer is done can settle it with its access. A core that
/// waits in a spin sees that as one that polls would.
#[test]
fn a_core_that_waits_sees_what_a_late_access_settles() {
    let words = [DATA + 8, COUNTS];
    let (starts, stops) = ((800..2000).step_by(48), std::iter::once(32));
    for core in 0..2 {
        compare_stops(&words, starts.clone(), stops.clone(), |wait| {
            let (part, source) = parts(&mut Random::new(wait.into())).swap_remove(0);
            let parts = [part];
            let programs = late_accesses(&BOARD, core, wait, &parts);
            let handlers =
                [0, 1].map(|id| handler(&BOARD, id, if id == core { &parts } else { &[] }));
            let route = (DPORT + [0x104, 0x218][core] + 4 * source, PARTS);
            chip_of(&programs, &handlers, [LEVEL; 2], vec![route])
        });
    }
}

/// The APP CPU sets and clears GPIO4 every cycle, while the PRO CPU reads a register in steps that
/// land a cycle after they start, so a store of the APP CPU can take the tick of its next one. Every
/// store still moves the pad, at least a cycle after the one before.
#[test]
fn a_late_access_of_the_other_core_takes_no_pulse_from_a_pad() {
    const LOOP: [u8; 3] = [0x06, 0xff, 0xff];
    for lead in 0..4 {
        let mut pro = Program::at(BOARD.code[0], &[pins::GPIO]);
        pro.l32r(5, 0).delay(8, 60);
        for _ in 0..lead {
            pro.nop();
        }
        for _ in 0..40 {
            let straddling = (pro.pc() + 3 + 4) & !3 | 2;
            pro.j(straddling);
            while pro.pc() < straddling {
                pro.raw(&[0]);
            }
            pro.l32i(6, 5, 0x04);
        }
        pro.raw(&LOOP);
        let mut app = Program::at(BOARD.code[1], &[pins::GPIO, 1 << 4]);
        app.l32r(2, 0).l32r(3, 1).s32i(3, 2, 0x24);
        for _ in 0..200 {
            app.s32i(3, 2, 0x08).s32i(3, 2, 0x0c);
        }
        app.raw(&LOOP);
        let handlers = [0, 1].map(|id| handler(&BOARD, id, &[]));
        let pad = vec![(pins::IO_MUX + 0x48, 2 << 12)];
        let mut chip = chip_of(&[pro, app], &handlers, [LEVEL; 2], pad);
        let halts = std::iter::from_fn(|| chip.run_until(Tick(20_000)));
        let changes: Vec<Tick> = halts
            .map(|halt| match halt {
                Halt::Change(change) => change.at,
                halt => panic!("{halt:?}"),
            })
            .collect();
        assert_eq!(changes.len(), 1 + 2 * 200);
        let cycle = chip.soc.clock.source.cpu();
        assert!(
            changes.windows(2).all(|w| w[0].0 + cycle <= w[1].0),
            "{lead}: {changes:?}"
        );
    }
}
