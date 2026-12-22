//! Stock sketches with SPI on the classic ESP32, and small devices that answer on MISO.

use super::run::{MS, on_both_roms, random_steps};
use super::wired::{Device, Put, Wired, wire, wire_split};
use super::{ROMS, chip, flash};
use orbe_espressif::esp32::Tick;

/// Answers each byte with the one before it, and the first with 0x5a, or the first ones with
/// `answers`.
struct Echo {
    cs: u8,
    sck: u8,
    mosi: u8,
    miso: u8,
    mode: u8,
    /// How long after SCK moves its MISO does.
    delay: u64,
    selected: bool,
    clock: bool,
    data: bool,
    bits: u8,
    taken: u8,
    given: u8,
    answers: Vec<u8>,
    /// The bytes it got while each fall of CS lasted.
    got: Vec<Vec<u8>>,
}

impl Echo {
    fn new([sck, miso, mosi, cs]: [u8; 4], mode: u8) -> Echo {
        Echo {
            cs,
            sck,
            mosi,
            miso,
            mode,
            delay: 3,
            selected: false,
            clock: false,
            data: false,
            bits: 0,
            taken: 0,
            given: 0,
            answers: vec![0x5a],
            got: Vec::new(),
        }
    }

    /// The next byte to give.
    fn next(&self) -> u8 {
        let sent = self.got.last().map_or(0, Vec::len);
        self.answers.get(sent).copied().unwrap_or(self.taken)
    }

    fn give(&self, at: Tick) -> Vec<Put> {
        let level = self.given >> 7 & 1 != 0;
        vec![(Tick(at.0 + self.delay), self.miso, Some(level))]
    }
}

impl Device for Echo {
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
            self.got.push(Vec::new());
            if !late {
                self.given = self.next();
                return self.give(at);
            }
        } else if pad == self.sck {
            self.clock = level;
            let idle = self.mode & 2 != 0;
            if !self.selected {
                return Vec::new();
            }
            if (level != idle) == late {
                self.given = if self.bits == 0 {
                    self.next()
                } else {
                    self.given << 1
                };
                return self.give(at);
            }
            self.taken = self.taken << 1 | u8::from(self.data);
            self.bits += 1;
            if self.bits == 8 {
                self.bits = 0;
                self.got.last_mut().unwrap().push(self.taken);
            }
        }
        Vec::new()
    }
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

#[test]
fn spi_talks_in_each_mode_at_each_speed() {
    on_both_roms(|rom| {
        let mut devices: Vec<Echo> = [(5, 0), (4, 1), (16, 2), (17, 3)]
            .map(|(cs, mode)| Echo::new([18, 19, 23, cs], mode))
            .into();
        devices.push(Echo::new([14, 12, 13, 15], 0));
        devices.push(Echo::new([25, 26, 27, 33], 0));
        let nets = [5, 4, 16, 17, 18, 19, 23, 14, 12, 13, 15, 25, 26, 27, 33];
        let mut all: Vec<&mut dyn Device> = Vec::new();
        all.extend(devices.iter_mut().map(|device| device as &mut dyn Device));
        let chip = &mut chip(rom, flash("spi"), &nets);
        let run = wire(chip, &nets, &mut all, 150);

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
        let got = |device: &Echo| -> Vec<Vec<u8>> {
            device
                .got
                .iter()
                .filter(|got| !got.is_empty())
                .cloned()
                .collect()
        };
        for device in &devices[1..4] {
            assert_eq!(got(device), modes, "mode {}", device.mode);
        }
        let mut writes = vec![0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77];
        writes.extend(&sent[..5]);
        writes.extend([1, 2, 3, 4, 5, 6, 0xc0, 0xde, 0xc0, 0xde, 0xc0, 0xde]);
        let mut first: Vec<Vec<u8>> = modes.into();
        first.extend(vec![sent.clone(); 7]);
        first.push(writes);
        assert_eq!(got(&devices[0]), first);
        assert_eq!(got(&devices[4]), [&sent[..3]]);
        assert_eq!(got(&devices[5]), [&sent[..3]]);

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

fn long_blocks(
    chip: &mut orbe_espressif::esp32::Esp32,
    step: impl FnMut() -> u64,
) -> (Wired, [Vec<Vec<u8>>; 3]) {
    let mut devices = [
        Echo::new([14, 12, 13, 15], 0),
        Echo::new([25, 26, 27, 33], 0),
        Echo::new([25, 26, 27, 32], 0),
    ];
    devices[1].answers = vec![0, 0, 0, 0, 0, 0xef, 0x40, 0x18, 0x77];
    devices[2].answers = vec![0, 0, 0, 0, 0xef, 0x40, 0x18, 0x77];
    let mut all = devices.each_mut().map(|device| device as &mut dyn Device);
    let run = wire_split(chip, &DMA_NETS, &mut all, Tick(120 * MS), step);
    (run, devices.map(|device| device.got))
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
            "done",
        ];
        assert_eq!(run.seen.app(), lines, "{}", rom.name);
        let sent: Vec<u8> = (0..6000).map(|n: u32| (n * 7 + (n >> 8)) as u8).collect();
        assert!(
            got[0] == [&sent[..5000], &sent[..]],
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
