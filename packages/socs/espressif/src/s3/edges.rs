//! What SPI2, SPI3 and RMT send by the edges of their pads, held against the same transfer sent
//! whole.

use orbe_xtensa::{Bus, Cycle, Width};

use super::soc::{GDMA, GPIO, IO_MUX, RMT, SPI2, SPI3, SYSTEM};
use super::*;
use crate::program::Program;

const CS: u8 = 10;
const MOSI: u8 = 11;
const SCLK: u8 = 12;
const MISO: u8 = 13;
/// A pad the program drives by hand.
const HAND: u8 = 5;

const BASE: u32 = 0x4037_0000;
const LIST: u32 = 0x3fce_0000;
const BYTES: u32 = 0x3fca_0000;
const COMMAND: u32 = 1 << 31;
const ADDRESS: u32 = 1 << 30;
const READS: u32 = 1 << 28;
const WRITES: u32 = 1 << 27;
const CK_OUT_EDGE: u32 = 1 << 9;
const CS_SETUP: u32 = 1 << 7;
const DUPLEX: u32 = 1 << 0;
const CK_IDLE_EDGE: u32 = 1 << 29;
const KEEP_ACTIVE: u32 = 1 << 30;
const USR: u32 = 1 << 24;
const UPDATE: u32 = 1 << 23;

/// Goes by its edges everywhere.
const EDGES: Whole = Whole {
    cs: 0,
    clock: 0,
    data: 0,
    miso: 0,
    pulses: 0,
    only: 0,
};

/// The tick of crystal cycle `n`, a CPU cycle at power-on.
fn c(n: u64) -> Tick {
    Tick(n * XTAL)
}

/// A chip that spins, after `stores`, one a cycle.
fn chip(takes: Whole, stores: &[(u32, u32)]) -> Esp32s3 {
    let mut program = Program::at(BASE, &[]);
    program.raw(&[0x06, 0xff, 0xff]);
    let image = program.image();
    let segments = [(BASE, image.as_slice())];
    let nets = [HAND, CS, MOSI, SCLK, MISO];
    let mut chip = Esp32s3::new(&nets, program.entry(), segments, None);
    chip.soc.gpio.whole = takes;
    for (cycle, &(address, value)) in (1..).zip(stores) {
        store(&mut chip, cycle, address, value);
    }
    chip
}

fn store(chip: &mut Esp32s3, cycle: u64, address: u32, value: u32) {
    let stored = (chip.soc.bus()).store(Cycle(cycle), address, Width::Word, value);
    assert_eq!(stored, Ok(()), "{address:#x}");
}

/// The transfer `user` sets on `spi`, with a command of 8 bits, an address of 24 and 8 bytes of
/// data, at 8 MHz with SCLK high for 2 of its 5 parts.
fn transfer(spi: u32, user: u32, misc: u32, dma: bool) -> Vec<(u32, u32)> {
    let [cs, clk, d, q] = [[110, 101, 103, 102], [71, 66, 68, 67]][usize::from(spi == SPI3)];
    let pad = |pad: u8, signal: u32| {
        let pad = 4 * u32::from(pad);
        [
            (IO_MUX + 4 + pad, 1 << 12 | 1 << 9),
            (GPIO + 0x554 + pad, signal),
        ]
    };
    let mut stores = [pad(CS, cs), pad(SCLK, clk), pad(MOSI, d)].concat();
    stores.extend([
        (IO_MUX + 4 + 4 * u32::from(MISO), 1 << 12 | 1 << 9),
        (GPIO + 0x154 + 4 * q, 1 << 7 | u32::from(MISO)),
        (spi + 0xe8, 0x3),
        (spi + 0x04, 0x00c3_5a96 << 8),
        (spi + 0x0c, 4 << 12 | 1 << 6 | 4),
        (spi + 0x10, user),
        (spi + 0x14, 23 << 27 | 2 << 17),
        (spi + 0x18, 7 << 28 | 0x9f),
        (spi + 0x1c, 63),
        (spi + 0x20, misc),
    ]);
    if dma {
        stores.extend([
            (SYSTEM + 0x1c, 0x640),
            (SYSTEM + 0x24, 0x1be),
            (GDMA + 0xa8, u32::from(spi == SPI3)),
            (GDMA + 0x80, LIST & 0xf_ffff | 1 << 21),
            (spi + 0x30, 1 << 28),
        ]);
    } else {
        stores.extend([(spi + 0x98, 0x3412_ff5a), (spi + 0x9c, 0x8001_7e42)]);
    }
    stores.push((spi, UPDATE));
    stores
}

const DATA: [u8; 8] = [0x5a, 0xff, 0x12, 0x34, 0x42, 0x7e, 0x01, 0x80];

/// Each move of a pad: its tick, and then the levels of `CS`, `SCLK`, `MOSI` and `HAND`.
type Moves = Vec<(Tick, [bool; 4])>;

/// Runs `chip` through cycle `through` in the steps `step` gives, with what `answer` makes of MOSI
/// on MISO.
fn moves(
    chip: &mut Esp32s3,
    through: u64,
    mut step: impl FnMut() -> u64,
    answer: impl Fn(bool) -> bool,
) -> Moves {
    let level = |chip: &Esp32s3, pad| chip.drive(pad) == PadDrive::High;
    let levels = |chip: &Esp32s3| [CS, SCLK, MOSI, HAND].map(|pad| level(chip, pad));
    let mut seen: Moves = Vec::new();
    let mut limit = chip.tick().0 / XTAL;
    while limit < through {
        limit = (limit + step()).min(through);
        while let Some(halt) = chip.run_until(c(limit)) {
            assert!(!matches!(halt, Halt::Fault(..)), "{halt:?}");
            let now = levels(chip);
            if seen.last().is_none_or(|(_, last)| *last != now) {
                seen.push((halt.at(), now));
            }
            chip.input(halt.at(), [(MISO, answer(now[2]))]);
        }
    }
    seen
}

/// The levels of MOSI at each edge that `latches`, with its tick.
fn latched(moves: &Moves, rising: bool) -> Vec<(Tick, bool)> {
    let pairs = moves.windows(2);
    let latches = pairs.filter(|pair| pair[0].1[1] != rising && pair[1].1[1] == rising);
    latches.map(|pair| (pair[1].0, pair[0].1[2])).collect()
}

/// The transfer has the bits, the clocks and the ends its record has, in each mode, from the
/// buffer and from DMA, and reads what is on MISO.
#[test]
fn a_transfer_moves_its_pads_as_its_record_says() {
    let descriptor = [1 << 31 | 1 << 30 | 8 << 12 | 8, BYTES, 0].map(u32::to_le_bytes);
    for (spi, dma) in [(SPI2, false), (SPI2, true), (SPI3, false), (SPI3, true)] {
        for (mode, flags) in [(0, 0), (1, CK_OUT_EDGE), (2, CK_OUT_EDGE), (3, 0)] {
            let idle = mode >= 2;
            let misc = u32::from(idle) * CK_IDLE_EDGE;
            let reads = if dma { 0 } else { READS | DUPLEX };
            let user = COMMAND | ADDRESS | WRITES | CS_SETUP | reads;
            let start = |takes, user| {
                let stores = transfer(spi, user, misc, dma);
                let mut chip = chip(takes, &stores);
                chip.soc.poke(BYTES, &DATA);
                chip.soc.poke(LIST, descriptor.as_flattened());
                while chip.run_until(c(39)).is_some() {}
                store(&mut chip, 40, spi, USR);
                chip
            };
            let what = format!("{spi:#x} mode {mode} dma {dma}");
            // A record has no mode.
            let mut whole = start(Whole::default(), user);
            let mut sent = Vec::new();
            while whole.run_until(c(2000)).is_some() {
                sent.extend(whole.take_transfers());
            }
            let [ref sent] = sent[..] else {
                panic!("{what}: {sent:?}");
            };
            assert_eq!((&sent.data[..], sent.pads.sclk), (&DATA[..], Some(SCLK)));

            let mut chip = start(EDGES, user | flags);
            assert!(chip.soc.spi[usize::from(spi == SPI3)].busy(sent.start));
            let seen = moves(&mut chip, 2000, || 2000, |mosi| !mosi);
            assert_eq!(chip.take_transfers().count(), 0, "{what}");
            let bytes = [&[0x9f, 0xc3, 0x5a, 0x96][..], &DATA].concat();
            let bits = bytes
                .iter()
                .flat_map(|b| (0..8).map(move |n| b >> (7 - n) & 1 != 0));
            // 60 ticks a clock, high for 24 of them.
            let part = if flags == 0 { 36 } else { 24 };
            let clocks = (0..).map(|n| Tick(sent.first.0 + 60 * n + part));
            let expected: Vec<_> = clocks.zip(bits).collect();
            assert_eq!(latched(&seen, mode == 0 || mode == 3), expected, "{what}");
            let raised: Vec<_> = (seen.windows(2))
                .filter(|pair| pair[0].1[0] != pair[1].1[0])
                .map(|pair| pair[1].0)
                .collect();
            assert_eq!((seen[0].0, seen[0].1[0]), (sent.start, false), "{what}");
            assert_eq!(raised, [sent.end], "{what}");
            assert_eq!(seen.last().unwrap().1[1], idle, "{what}");
            if !dma {
                let read = [0x98, 0x9c].map(|word| chip.load_word(spi + word).unwrap());
                let read: Vec<u8> = read.iter().flat_map(|word| word.to_le_bytes()).collect();
                assert_eq!(read, DATA.map(|byte| !byte), "{what}");
            }
        }
    }
}

/// A read after the command keeps MOSI and takes the target's bits, and with
/// `SPI_CS_KEEP_ACTIVE` CS stays low until a transfer without it ends.
#[test]
fn a_read_and_a_kept_chip_select_go_by_edges() {
    let user = COMMAND | READS;
    let mut chip = chip(EDGES, &transfer(SPI2, user, KEEP_ACTIVE, false));
    store(&mut chip, 40, SPI2, USR);
    let seen = moves(&mut chip, 1000, || 1000, |_| true);
    assert_eq!(latched(&seen, true).len(), 8 + 64);
    assert!(latched(&seen, true)[8..].iter().all(|&(_, mosi)| mosi));
    assert_eq!(chip.load_word(SPI2 + 0x98), Ok(u32::MAX));
    assert!(!seen.last().unwrap().1[0], "CS stays low");
    for (cycle, address, value) in [(1010, 0x20, 0), (1011, 0, UPDATE), (1012, 0, USR)] {
        store(&mut chip, cycle, SPI2 + address, value);
    }
    let seen = moves(&mut chip, 2000, || 1000, |_| true);
    let selects: Vec<bool> = seen.iter().map(|(_, levels)| levels[0]).collect();
    assert!(selects.last() == Some(&true) && selects.iter().filter(|cs| **cs).count() == 1);
}

/// A pad the program moves in the middle of a transfer moves there, and the transfer goes on. The
/// run is the same in any steps, and from a copy put back.
#[test]
fn a_transfer_by_edges_is_the_same_however_the_run_splits() {
    let user = COMMAND | ADDRESS | WRITES | READS | DUPLEX | CS_SETUP;
    let start = || {
        let mut chip = chip(EDGES, &transfer(SPI2, user, 0, false));
        let hand = 4 * u32::from(HAND);
        store(&mut chip, 30, IO_MUX + 4 + hand, 1 << 12);
        store(&mut chip, 31, GPIO + 0x24, 1 << HAND);
        store(&mut chip, 40, SPI2, USR);
        chip
    };
    let run = |mut step: Box<dyn FnMut() -> u64>, put_back: bool| {
        let mut chip = start();
        let mut seen = moves(&mut chip, 200, &mut step, |mosi| !mosi);
        store(&mut chip, 201, GPIO + 0x08, 1 << HAND);
        if put_back {
            let mut ahead = chip.clone();
            moves(&mut ahead, 700, || 700, |mosi| mosi);
            ahead.copy_from(&chip);
            chip = ahead;
        }
        seen.extend(moves(&mut chip, 1000, &mut step, |mosi| !mosi));
        let read = [0x98, 0x9c].map(|word| chip.load_word(SPI2 + word).unwrap());
        (seen, read)
    };
    let whole = run(Box::new(|| 1000), false);
    let by_hand: Vec<_> = (whole.0.windows(2))
        .filter(|pair| pair[0].1[3] != pair[1].1[3])
        .map(|pair| pair[1].0)
        .collect();
    assert_eq!(by_hand, [c(201)]);
    assert_eq!(latched(&whole.0, true).len(), 8 * 12);
    assert_eq!(run(Box::new(|| 1), false), whole);
    assert_eq!(run(Box::new(|| 1000), true), whole);
    let mut seed = 7u64;
    let uneven = move || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        1 + (seed >> 33) % 37
    };
    assert_eq!(run(Box::new(uneven), true), whole);
}

/// An RMT transmission has each level for as long as its train does, and then the idle level.
#[test]
fn a_transmission_moves_its_pads_as_its_train_says() {
    let entry = |high: u32, low: u32| high | 1 << 15 | low << 16;
    let mut stores = vec![
        (SYSTEM + 0x18, 0xf9c1_e06f | 1 << 9),
        (SYSTEM + 0x20, 1 << 9),
        (SYSTEM + 0x20, 0),
        (IO_MUX + 4 + 4 * u32::from(MOSI), 1 << 12),
        (GPIO + 0x554 + 4 * u32::from(MOSI), 81),
        (RMT + 0xc0, 1 | 1 << 24 | 1 << 26),
    ];
    let entries = [entry(32, 68), entry(64, 36), entry(5, 1), entry(9, 0)];
    stores.extend((0..).map(|n| RMT + 0x800 + 4 * n).zip(entries));
    stores.push((RMT + 0x20, 1 | 1 << 4 | 1 << 6 | 1 << 8 | 1 << 16));
    let mut whole = chip(Whole::default(), &stores);
    let mut trains = Vec::new();
    while whole.run_until(c(1000)).is_some() {
        trains.extend(whole.take_trains());
    }
    let [ref train] = trains[..] else {
        panic!("{trains:?}");
    };
    let mut at = train.start.0;
    let mut expected = Vec::new();
    for &(level, ps) in &train.pulses {
        expected.push((Tick(at), level));
        at += ps * 480 / 1_000_000;
    }
    assert_eq!(Tick(at), train.end);
    expected.push((train.end, false));
    for steps in [1000, 1, 7] {
        let mut chip = chip(EDGES, &stores);
        let seen = moves(&mut chip, 1000, || steps, |_| false);
        assert_eq!(chip.take_trains().count(), 0);
        let seen: Vec<_> = seen.iter().map(|(at, levels)| (*at, levels[2])).collect();
        assert_eq!(seen[seen.len() - expected.len()..], expected);
    }
    // An inverted pad has no train.
    let inverted = (GPIO + 0x554 + 4 * u32::from(MOSI), 81 | 1 << 9);
    stores[4] = inverted;
    let seen = moves(&mut chip(EDGES, &stores), 1000, || 1000, |_| false);
    let seen: Vec<_> = seen.iter().map(|(at, levels)| (*at, !levels[2])).collect();
    assert_eq!(seen[seen.len() - expected.len()..], expected);
}
