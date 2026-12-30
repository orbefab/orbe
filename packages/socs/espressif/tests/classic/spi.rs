//! Stock sketches with SPI on the classic ESP32, and small devices that answer on MISO.

use super::run::{MS, on_both_roms, random_steps};
use super::wired::{Device, Put, Wired, wire, wire_split};
use super::{ROMS, chip, flash};
use orbe_espressif::esp32::{Esp32, Tick, Transfer};

/// What an SPI device does with the bytes it gets.
pub trait Bytes {
    /// CS fell.
    fn select(&mut self) {}
    /// SCK rose while CS was high.
    fn clock_unselected(&mut self) {}
    /// The byte to give while the next one comes.
    fn next(&mut self) -> u8;
    fn take(&mut self, byte: u8);
}

/// A device on four pads.
pub struct Port<B> {
    sck: u8,
    miso: u8,
    mosi: u8,
    cs: u8,
    mode: u8,
    pub bytes: B,
    /// How long after SCK moves its MISO does.
    delay: u64,
    selected: bool,
    data: bool,
    bits: u8,
    taken: u8,
    given: u8,
}

impl<B: Bytes> Port<B> {
    pub fn new([sck, miso, mosi, cs]: [u8; 4], mode: u8, bytes: B) -> Port<B> {
        Port {
            sck,
            miso,
            mosi,
            cs,
            mode,
            bytes,
            delay: 3,
            selected: false,
            data: false,
            bits: 0,
            taken: 0,
            given: 0,
        }
    }

    fn give(&self, at: Tick) -> Vec<Put> {
        let level = self.given >> 7 & 1 != 0;
        vec![(Tick(at.0 + self.delay), self.miso, Some(level))]
    }
}

impl<B: Bytes> Device for Port<B> {
    fn take(&mut self, transfer: &Transfer) {
        if transfer.pads.sck == Some(self.sck) && self.selected {
            assert_eq!(transfer.pads.mosi, Some(self.mosi));
            assert_eq!(self.bits, 0, "bytes in the middle of one");
            transfer
                .bytes
                .iter()
                .for_each(|&byte| self.bytes.take(byte));
        }
    }

    fn see(&mut self, at: Tick, pad: u8, level: bool) -> Vec<Put> {
        let late = self.mode & 1 != 0;
        if pad == self.mosi {
            self.data = level;
        } else if pad == self.cs {
            self.selected = !level;
            if level {
                return vec![(Tick(at.0 + self.delay), self.miso, None)];
            }
            self.bits = 0;
            self.bytes.select();
            if !late {
                self.given = self.bytes.next();
                return self.give(at);
            }
        } else if pad == self.sck {
            let idle = self.mode & 2 != 0;
            if !self.selected {
                if level {
                    self.bytes.clock_unselected();
                }
                return Vec::new();
            }
            if (level != idle) == late {
                self.given = if self.bits == 0 {
                    self.bytes.next()
                } else {
                    self.given << 1
                };
                return self.give(at);
            }
            self.taken = self.taken << 1 | u8::from(self.data);
            self.bits += 1;
            if self.bits == 8 {
                self.bits = 0;
                self.bytes.take(self.taken);
            }
        }
        Vec::new()
    }
}

/// Answers each byte with the one before it, and the first with 0x5a, or the first ones with
/// `answers`.
pub struct Echo {
    answers: Vec<u8>,
    /// The bytes it got while each fall of CS lasted.
    pub got: Vec<Vec<u8>>,
}

impl Bytes for Echo {
    fn select(&mut self) {
        self.got.push(Vec::new());
    }

    fn next(&mut self) -> u8 {
        let got = self.got.last().expect("a fall of CS");
        let last = got.last().copied().unwrap_or(0);
        self.answers.get(got.len()).copied().unwrap_or(last)
    }

    fn take(&mut self, byte: u8) {
        self.got.last_mut().expect("a fall of CS").push(byte);
    }
}

pub fn echo(pads: [u8; 4], mode: u8, answers: &[u8]) -> Port<Echo> {
    let got = Vec::new();
    let answers = answers.into();
    Port::new(pads, mode, Echo { answers, got })
}

/// Ticks per APB clock.
const APB: u64 = 6;

/// The times of SCK while CS is low, once for each fall of CS that came with a clock.
#[derive(Debug, PartialEq)]
struct Clocks {
    /// From the fall of CS to the first edge, and from the last edge to its rise.
    around: [u64; 2],
    /// Each length of time SCK stayed high and low.
    high: Vec<u64>,
    low: Vec<u64>,
    count: usize,
}

fn clocks(run: &Wired, sck: u8, cs: u8) -> Vec<Clocks> {
    let level = |pad| move |change: &&(Tick, u8, bool)| change.1 == pad;
    let selects: Vec<_> = run.changes.iter().filter(level(cs)).collect();
    let mut all = Vec::new();
    for select in selects.windows(2).filter(|pair| !pair[0].2) {
        let (from, to) = (select[0].0.0, select[1].0.0);
        let edges = run.changes.iter().filter(level(sck));
        let edges: Vec<_> = edges
            .filter(|edge| (from..=to).contains(&edge.0.0))
            .collect();
        let [Some(first), Some(last)] = [edges.first(), edges.last()] else {
            continue;
        };
        let lengths = |high| {
            let pairs = edges.windows(2).filter(move |pair| pair[0].2 == high);
            let mut lengths: Vec<u64> = pairs.map(|pair| pair[1].0.0 - pair[0].0.0).collect();
            lengths.sort_unstable();
            lengths.dedup();
            lengths
        };
        all.push(Clocks {
            around: [first.0.0 - from, to - last.0.0],
            high: lengths(true),
            low: lengths(false),
            count: edges.len() / 2,
        });
    }
    all
}

const NETS: [u8; 15] = [5, 4, 16, 17, 18, 19, 23, 14, 12, 13, 15, 25, 26, 27, 33];

/// Runs the sketch that talks to a device in each mode, and then to two on the other bus.
fn talk(chip: &mut Esp32) -> (Wired, Vec<Vec<Vec<u8>>>) {
    let mut devices: Vec<Port<Echo>> = [(5, 0), (4, 1), (16, 2), (17, 3)]
        .map(|(cs, mode)| echo([18, 19, 23, cs], mode, &[0x5a]))
        .into();
    devices.push(echo([14, 12, 13, 15], 0, &[0x5a]));
    devices.push(echo([25, 26, 27, 33], 0, &[0x5a]));
    let mut all: Vec<&mut dyn Device> = Vec::new();
    all.extend(devices.iter_mut().map(|device| device as &mut dyn Device));
    let run = wire(chip, &NETS, &mut all, 150);
    let got = |device: Port<Echo>| {
        let got = device.bytes.got.into_iter();
        got.filter(|got| !got.is_empty()).collect()
    };
    (run, devices.into_iter().map(got).collect())
}

#[test]
fn spi_talks_in_each_mode_at_each_speed() {
    on_both_roms(|rom| {
        let (run, got) = talk(&mut chip(rom, flash("spi"), &NETS));
        let mut lines: Vec<String> = Vec::new();
        for mode in 0..4 {
            lines.push(format!("mode {mode} order 1: 5a a512 34deadbe"));
            lines.push(format!("mode {mode} order 0: 5a 34a5 adbeef12"));
        }
        // Past 26.7 MHz MISO comes too late through the matrix.
        for (mhz, right) in [
            ("0.1", 100),
            ("1.0", 100),
            ("8.0", 100),
            ("20.0", 100),
            ("27.0", 100),
            ("40.0", 0),
            ("80.0", 0),
        ] {
            lines.push(format!("{mhz} MHz: {right} right"));
        }
        lines.extend(["CS of its own: 3 right", "on other pins: 3 right", "done"].map(Into::into));
        assert_eq!(run.seen.app(), lines, "{}", rom.name);

        // Every device got the bytes the sketch sent, the bits of each the other way round with the
        // low one first.
        let sent: Vec<u8> = (0..100).map(|n: u32| (n * 7 + 1) as u8).collect();
        let modes = [
            vec![0xa5, 0x12, 0x34, 0xde, 0xad, 0xbe, 0xef],
            [0xa5, 0x34, 0x12, 0xef, 0xbe, 0xad, 0xde]
                .map(u8::reverse_bits)
                .into(),
        ];
        assert!(got[1..4].iter().all(|got| *got == modes), "{got:02x?}");
        let mut writes = vec![0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77];
        writes.extend(&sent[..5]);
        writes.extend([1, 2, 3, 4, 5, 6, 0xc0, 0xde, 0xc0, 0xde, 0xc0, 0xde]);
        let mut first: Vec<Vec<u8>> = modes.into();
        first.extend(vec![sent.clone(); 7]);
        first.push(writes);
        assert_eq!(got[0], first);
        assert_eq!(got[4], [&sent[..3]]);
        assert_eq!(got[5], [&sent[..3]]);

        // SCK in APB clocks: the two halves, and the longer one high where the count is odd.
        let speeds = &clocks(&run, 18, 5)[2..9];
        for (speed, [high, low]) in
            speeds
                .iter()
                .zip([[400, 400], [40, 40], [5, 5], [2, 2], [2, 1], [1, 1]])
        {
            assert_eq!(speed.high, [high * APB]);
            assert_eq!(speed.low[0], low * APB);
            assert_eq!(speed.count, 800);
        }
        assert_eq!(
            (&speeds[6].high[..], speeds[6].low[0]),
            (&[3][..], 3),
            "80 MHz"
        );
        // The controller's own CS falls a clock before the first one.
        let own = Clocks {
            around: [30 * APB, APB],
            high: vec![10 * APB],
            low: vec![10 * APB],
            count: 24,
        };
        assert_eq!(clocks(&run, 14, 15)[0], own);
        assert_eq!(clocks(&run, 25, 33)[0], own);
    });
}

const DMA_NETS: [u8; 9] = [14, 12, 13, 15, 25, 26, 27, 33, 32];

fn long_blocks(chip: &mut Esp32, step: impl FnMut() -> u64) -> (Wired, [Vec<Vec<u8>>; 3]) {
    let mut devices = [
        echo([14, 12, 13, 15], 0, &[0x5a]),
        echo([25, 26, 27, 33], 0, &[0x5a]),
        echo([25, 26, 27, 32], 0, &[0x5a]),
    ];
    devices[1].bytes.answers = vec![0, 0, 0, 0, 0, 0xef, 0x40, 0x18, 0x77];
    devices[2].bytes.answers = vec![0, 0, 0, 0, 0xef, 0x40, 0x18, 0x77];
    let mut all = devices.each_mut().map(|device| device as &mut dyn Device);
    let run = wire_split(chip, &DMA_NETS, &mut all, Tick(125 * MS), step);
    (run, devices.map(|device| device.bytes.got))
}

#[test]
fn spi_sends_long_blocks_with_its_dma() {
    on_both_roms(|rom| {
        let (run, got) = long_blocks(&mut chip(rom, flash("spidma"), &DMA_NETS), || u64::MAX);
        assert_eq!(run.seen.fault(), None);
        let lines = [
            "open: 0",
            "40 MHz on its own pins: 0 0, 5000 right, beside the loop",
            "with no read: 0 0, beside the loop",
            "open: 0",
            "read: 0 ef 40 18 77",
            "open: 0",
            "at 40 MHz: 0 ef 40 18 77",
            "chain: 5a 11 22 33, 44 55 66 77",
            "done",
        ];
        assert_eq!(run.seen.app(), lines, "{}", rom.name);
        let sent: Vec<u8> = (0..6000).map(|n: u32| (n * 7 + (n >> 8)) as u8).collect();
        // CS stays low between the two transfers of the chain.
        let chain = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
        assert!(
            got[0] == [&sent[..5000], &sent[..], &chain],
            "what the first device got"
        );
        for got in &got[1..] {
            assert_eq!(got.last().unwrap()[..4], [0x9f, 0x12, 0x34, 0x56]);
        }
        let block = &clocks(&run, 14, 15)[0];
        let expected = ([APB].as_slice(), [APB].as_slice(), 40_000);
        assert_eq!((&block.high[..], &block.low[..], block.count), expected);
    });
}

#[test]
fn long_blocks_go_the_same_in_any_steps() {
    let start = chip(&ROMS[1], flash("spidma"), &DMA_NETS);
    let whole = long_blocks(&mut start.clone(), || u64::MAX);
    for seed in 1..=2 {
        let split = long_blocks(&mut start.clone(), random_steps(seed));
        assert!(whole == split, "with steps from seed {seed}");
    }
}

/// The changes of `pads` in `run`.
fn on(run: &Wired, pads: &[u8]) -> Vec<(Tick, u8, bool)> {
    let changes = run.changes.iter().copied();
    changes.filter(|change| pads.contains(&change.1)).collect()
}

/// Takes bytes as a display does, each with the level of DC at its last bit.
struct Panel {
    dc: bool,
    got: Vec<Vec<(bool, u8)>>,
}

impl Bytes for Panel {
    fn select(&mut self) {
        self.got.push(Vec::new());
    }

    fn next(&mut self) -> u8 {
        0
    }

    fn take(&mut self, byte: u8) {
        let selected = self.got.last_mut().expect("a fall of CS");
        selected.push((self.dc, byte));
    }
}

struct Display(Port<Panel>);

impl Device for Display {
    fn see(&mut self, at: Tick, pad: u8, level: bool) -> Vec<Put> {
        if pad == 2 {
            self.0.bytes.dc = level;
        }
        self.0.see(at, pad, level);
        Vec::new()
    }

    fn take(&mut self, transfer: &Transfer) {
        self.0.take(transfer);
    }
}

const PANEL_NETS: [u8; 6] = [14, 13, 4, 2, 5, 1];

fn panel(chip: &mut Esp32, step: impl FnMut() -> u64) -> (Wired, Vec<Vec<(bool, u8)>>) {
    let panel = Panel {
        dc: false,
        got: Vec::new(),
    };
    // It has no MISO, which `see` drops.
    let mut display = Display(Port::new([14, 12, 13, 4], 0, panel));
    let run = wire_split(chip, &PANEL_NETS, &mut [&mut display], Tick(135 * MS), step);
    assert_eq!(run.seen.fault(), None);
    // GPIO4's pull-down selects it until the sketch starts.
    let got = display.0.bytes.got.into_iter();
    (run, got.filter(|got| !got.is_empty()).collect())
}

#[test]
fn bytes_told_whole_come_out_as_their_edges_do() {
    let mut start = chip(&ROMS[1], flash("spimiddle"), &PANEL_NETS);
    let edges = panel(&mut start.clone(), || u64::MAX);
    start.tell_transfers(&[14], &[4], &[]);
    let whole = panel(&mut start.clone(), || u64::MAX);
    assert_eq!(whole.0.seen.app(), edges.0.seen.app());
    assert_eq!(whole.0.seen.app().last().unwrap(), "done");
    assert!(whole.0.seen.sent == edges.0.seen.sent, "the prints' times");
    assert_eq!(whole.1, edges.1);
    let others = [4, 2, 5, 1];
    assert!(on(&whole.0, &others) == on(&edges.0, &others));
    assert!(on(&whole.0, &[14]).len() < 4, "SCK rests");
    let counts: Vec<usize> = whole.1.iter().map(Vec::len).collect();
    assert_eq!(counts[0], 256);
    assert!(counts[1] > 60 && counts[2] > 40, "{counts:?}");
    assert_eq!(counts[3..], [256, 256]);
    for seed in 1..=3 {
        let split = panel(&mut start.clone(), random_steps(seed));
        assert!(whole == split, "with steps from seed {seed}");
    }
}

#[test]
fn long_blocks_told_whole_come_out_as_their_edges_do() {
    let mut start = chip(&ROMS[1], flash("spidma"), &DMA_NETS);
    let edges = long_blocks(&mut start.clone(), || u64::MAX);
    start.tell_transfers(&[14, 25], &[15, 32, 33], &[]);
    let whole = long_blocks(&mut start.clone(), || u64::MAX);
    // A device gives nothing back in a transfer told whole, so only what it got is the same.
    assert!(whole.1 == edges.1, "what the devices got");
    let split = long_blocks(&mut start, random_steps(3));
    assert!(whole == split, "with steps from a seed");
}
