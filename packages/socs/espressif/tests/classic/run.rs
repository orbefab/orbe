//! Runs a chip with levels put on its pads, and reads back what a UART's pad sends.

use super::{ROMS, Rom, chip, flash};
use orbe_espressif::esp32::{Esp32, Halt, PadDrive, Record, TICK_HZ, Tick, Train};

/// A level put on a pad's net from a tick on.
pub type Input = (Tick, u8, bool);

pub const MS: u64 = TICK_HZ / 1000;

/// How a UART frames a byte.
#[derive(Clone, Copy)]
pub struct Frame {
    pub baud: u64,
    pub bits: u32,
    /// An even parity bit after the data.
    pub parity: bool,
}

impl Frame {
    /// Bit `n` of a frame that starts at `at`.
    fn bit(&self, at: Tick, n: u64) -> Tick {
        Tick(at.0 + n * TICK_HZ / self.baud)
    }

    fn levels(&self, byte: u8) -> Vec<bool> {
        let mut levels = vec![false];
        levels.extend((0..self.bits).map(|bit| byte >> bit & 1 != 0));
        levels.extend(self.parity.then(|| !byte.count_ones().is_multiple_of(2)));
        levels.push(true);
        levels
    }

    /// The levels that send `bytes` to `pad` back to back, from `at` on.
    pub fn send(&self, pad: u8, at: Tick, bytes: &[u8]) -> Vec<Input> {
        let levels = bytes.iter().flat_map(|&byte| self.levels(byte));
        let levels = levels.zip(0..);
        levels
            .map(|(level, n)| (self.bit(at, n), pad, level))
            .collect()
    }

    /// The bytes that `edges` send, from the first fall at or after `from`, each sampled in the
    /// middle of its bits.
    pub fn read(&self, edges: &[(Tick, bool)], from: Tick) -> Vec<u8> {
        let level = |at: Tick| {
            let before = edges.partition_point(|&(edge, _)| edge <= at);
            before == 0 || edges[before - 1].1
        };
        let mut bytes = Vec::new();
        let mut from = from;
        while let Some(&(start, _)) = edges.iter().find(|&&(at, high)| at >= from && !high) {
            let middle = Tick(start.0 + TICK_HZ / self.baud / 2);
            let count = self.levels(0).len() as u64;
            let sampled: Vec<bool> = (0..count).map(|n| level(self.bit(middle, n))).collect();
            let data = sampled[1..=self.bits as usize].iter().rev();
            let byte = data.fold(0, |byte, &high| byte << 1 | u8::from(high));
            assert_eq!(sampled, self.levels(byte), "a frame at {start:?}");
            bytes.push(byte);
            from = self.bit(middle, count - 1);
        }
        bytes
    }
}

/// What a run showed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub halts: Vec<Halt>,
    /// The RMT sends told whole.
    pub trains: Vec<Train>,
    pub sent: [Vec<(Tick, u8)>; 3],
    pub end: Tick,
}

impl Seen {
    pub fn text(&self, uart: usize) -> String {
        let bytes = self.sent[uart].iter().map(|&(_, byte)| byte).collect();
        String::from_utf8(bytes).unwrap()
    }

    /// The lines the app printed on UART0 after its last start.
    pub fn app(&self) -> Vec<String> {
        let text = self.text(0);
        let (_, started) = text.rsplit_once("\nentry 0x").expect(&text);
        let (_, app) = started.split_once("\r\n").expect(&text);
        let lines = app.lines().skip_while(|line| line.is_empty());
        lines.map(str::to_owned).collect()
    }

    /// The reset cause the ROM printed at each start.
    pub fn causes(&self) -> Vec<String> {
        let text = self.text(0);
        let lines = text.lines().filter_map(|line| line.strip_prefix("rst:"));
        lines
            .map(|line| line.split(',').next().unwrap().to_owned())
            .collect()
    }

    /// The levels `pad` drove, or would have but for a send told whole, from the first time it was
    /// high.
    pub fn edges(&self, pad: u8) -> Vec<(Tick, bool)> {
        let changes = self.halts.iter().filter_map(|halt| match halt {
            Halt::Change(change) if change.pad == pad => match change.drive {
                PadDrive::High => Some((change.at, true)),
                PadDrive::Low => Some((change.at, false)),
                _ => None,
            },
            _ => None,
        });
        let trains = self.trains.iter().filter(|train| train.pad == pad);
        let mut edges: Vec<_> = changes.chain(trains.flat_map(levels)).collect();
        edges.sort_by_key(|&(at, _)| at);
        edges.dedup_by_key(|&mut (_, high)| high);
        edges.into_iter().skip_while(|&(_, high)| !high).collect()
    }

    /// What ended the run, if the chip did something the model does not.
    pub fn fault(&self) -> Option<String> {
        match self.halts.last() {
            Some(Halt::Fault(_, fault)) => Some(fault.to_string()),
            _ => None,
        }
    }
}

/// Each level of `train` with the tick it began at, and the level the pad rests at after it.
fn levels(train: &Train) -> Vec<(Tick, bool)> {
    let tick = |ps: u64| {
        let ticks = u128::from(ps) * u128::from(TICK_HZ);
        Tick(((ticks + 500_000_000_000) / 1_000_000_000_000) as u64)
    };
    // From the train's own end, whose picosecond is as near to its tick as each level's is.
    let whole: u64 = train.pulses.iter().map(|&(_, lasts)| lasts).sum();
    let mut left = whole;
    let mut edges = Vec::new();
    for &(level, lasts) in &train.pulses {
        edges.push((Tick(train.end.0 - tick(left).0), level));
        left -= lasts;
    }
    assert_eq!(edges[0].0, train.start);
    edges.push((train.end, train.idle));
    edges
}

/// The voltage on each analog pad: nothing, too little to read and too much on three of them, a
/// knob on GPIO34 that turns from 0 to 3.3 V in a second, and a voltage of its own on each other.
pub fn volts(at: Tick, pad: u8) -> f64 {
    match pad {
        36 => 0.0,
        37 => 0.1,
        39 => 3.3,
        33 => 0.7,
        26 => 0.9,
        34 => (at.0 % (1000 * MS)) as f64 / (1000 * MS) as f64 * 3.3,
        _ => 0.2 + 0.075 * f64::from(pad),
    }
}

/// Runs `chip` through `end` with `inputs`, in steps no longer than `step` gives each time.
pub fn run_split(
    chip: &mut Esp32,
    inputs: &[Input],
    end: Tick,
    mut step: impl FnMut() -> u64,
) -> Seen {
    let mut inputs = inputs.to_vec();
    inputs.sort_by_key(|&(at, ..)| at);
    let mut inputs = inputs.into_iter().peekable();
    let mut seen = Seen::default();
    let mut at = chip.tick();
    while at < end {
        // An input at a tick comes after all the chip does before it.
        let next = inputs
            .peek()
            .map_or(end, |&(input, ..)| Tick(input.0 - 1).min(end));
        at = Tick(at.0.saturating_add(step())).min(next);
        while let Some(halt) = chip.run_until(at) {
            seen.halts.push(halt);
            match halt {
                Halt::Fault(..) => {
                    at = end;
                    break;
                }
                Halt::Sample(at, pad) => chip.sample(pad, volts(at, pad)),
                Halt::Change(_) => {}
                Halt::Record(_) => match chip.take_record() {
                    Record::Pulses(train) => seen.trains.push(train),
                    _ => unreachable!("nothing asks for another"),
                },
                Halt::Sent(_) | Halt::Load(_) | Halt::Aired(_) => {
                    unreachable!("nothing asks for it")
                }
            }
        }
        while let Some((when, pad, level)) = inputs.next_if(|&(when, ..)| when.0 - 1 <= at.0) {
            chip.input(when, pad, level);
        }
    }
    seen.sent = [0, 1, 2].map(|uart| chip.take_sent(uart));
    seen.end = chip.tick();
    seen
}

/// Runs `chip` through `end` with `inputs`, in the fewest steps.
pub fn run(chip: &mut Esp32, inputs: &[Input], end: Tick) -> Seen {
    run_split(chip, inputs, end, || u64::MAX)
}

/// Runs `test` on each ROM, both at once.
pub fn on_both_roms(test: impl Fn(&Rom) + Sync) {
    std::thread::scope(|scope| {
        for rom in &ROMS {
            let test = &test;
            scope.spawn(move || test(rom));
        }
    });
}

/// Runs `test` on the ROM of chip revision 3, for a sketch whose code under test is all in flash.
pub fn on_the_newest_rom(test: impl Fn(&Rom)) {
    test(super::ROMS.last().expect("a ROM"));
}

/// The sketch `name` from power-on through `ms`, with nets on `nets`. It uses nothing the model
/// refuses.
pub fn sketch(rom: &Rom, name: &str, nets: &[u8], inputs: &[Input], ms: u64) -> Seen {
    let seen = run(&mut chip(rom, flash(name), nets), inputs, Tick(ms * MS));
    assert_eq!(seen.fault(), None, "{}: {}", rom.name, seen.text(0));
    seen
}

/// Steps of up to 4 ms at random, as a scheduler that lands anywhere would take them.
pub fn random_steps(seed: u64) -> impl FnMut() -> u64 {
    let mut state = seed;
    move || {
        // Steele and Vigna's SplitMix64.
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (state ^ state >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let mixed = (mixed ^ mixed >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        1 + (mixed ^ mixed >> 31) % (4 * MS)
    }
}

/// Runs the sketch `name` twice whole and three times in random steps, which all agree.
pub fn split(name: &str, nets: &[u8], inputs: &[Input], ms: u64) {
    split_from(&chip(&ROMS[1], flash(name), nets), name, inputs, ms);
}

/// Runs `start`, which has the sketch `name`, twice whole and three times in random steps, which
/// all agree, and gives what they show.
pub fn split_from(start: &Esp32, name: &str, inputs: &[Input], ms: u64) -> Seen {
    let end = Tick(ms * MS);
    let whole = run(&mut start.clone(), inputs, end);
    assert_eq!(whole.fault(), None);
    assert!(
        whole == run(&mut start.clone(), inputs, end),
        "{name} again"
    );
    for seed in 1..=3 {
        let split = run_split(&mut start.clone(), inputs, end, random_steps(seed));
        assert_eq!(split.halts, whole.halts, "{name}, seed {seed}");
        assert!(split == whole, "{name}, seed {seed}");
    }
    whole
}
