//! Stock sketches with Wire on the classic ESP32, and small devices that answer on SCL and SDA.

use super::run::{MS, on_both_roms, random_steps};
use super::wired::{Device, Put, US, Wired, wire, wire_split};
use super::{ROMS, chip, flash};
use orbe_espressif::esp32::{Esp32, Events, Halt, Tick};
use orbe_mcu::{I2cHold, I2cOp};

/// What answers behind an I2C address.
pub trait Registers {
    /// The device is addressed, to be read or written.
    fn start(&mut self, read: bool);
    /// Takes a byte, and returns whether it sends an ACK.
    fn write(&mut self, byte: u8) -> bool;
    fn read(&mut self) -> u8;
    /// How long it holds SCL low after the ACK of the byte it just got.
    fn holds(&self) -> u64 {
        0
    }
}

/// 256 bytes behind an address byte that counts up, as a small EEPROM or a sensor has them.
pub struct Memory {
    pub bytes: [u8; 256],
    at: u8,
    addressed: bool,
}

impl Memory {
    pub fn new() -> Memory {
        Memory {
            bytes: [0xff; 256],
            at: 0,
            addressed: false,
        }
    }

    fn next(&mut self) -> usize {
        let at = self.at;
        self.at = at.wrapping_add(1);
        at.into()
    }
}

impl Registers for Memory {
    fn start(&mut self, _read: bool) {
        self.addressed = false;
    }

    fn write(&mut self, byte: u8) -> bool {
        if std::mem::replace(&mut self.addressed, true) {
            let at = self.next();
            self.bytes[at] = byte;
        } else {
            self.at = byte;
        }
        true
    }

    fn read(&mut self) -> u8 {
        let at = self.next();
        self.bytes[at]
    }
}

/// Holds SCL low for 100 us times the byte it got.
#[derive(Default)]
struct Slow(u64);

impl Registers for Slow {
    fn start(&mut self, _read: bool) {
        self.0 = 0;
    }

    fn write(&mut self, byte: u8) -> bool {
        self.0 = byte.into();
        true
    }

    fn read(&mut self) -> u8 {
        0
    }

    fn holds(&self) -> u64 {
        self.0 * 100 * US
    }
}

/// Holds a pad's net low for good.
struct Stuck(u8);

impl Device for Stuck {
    fn see(&mut self, at: Tick, pad: u8, _level: bool) -> Vec<Put> {
        (pad == self.0)
            .then_some((at, pad, Some(false)))
            .into_iter()
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Turn {
    /// No start yet, or another device's address.
    Rests,
    Address,
    Takes,
    Gives,
}

/// A device at one address, on two pads.
pub struct Target<R> {
    scl: u8,
    sda: u8,
    address: u8,
    pub registers: R,
    /// How long after SCL falls its SDA moves.
    delay: u64,
    levels: [bool; 2],
    turn: Turn,
    bits: u8,
    byte: u8,
    /// Each start and stop, and each byte on the bus with whether it had an ACK.
    log: Vec<String>,
}

impl<R: Registers> Target<R> {
    pub fn new([sda, scl]: [u8; 2], address: u8, registers: R) -> Target<R> {
        Target {
            scl,
            sda,
            address,
            registers,
            delay: 3 * US / 10,
            levels: [true; 2],
            turn: Turn::Rests,
            bits: 0,
            byte: 0,
            log: Vec::new(),
        }
    }

    /// SCL rose, with `sda` on the line.
    fn rise(&mut self, sda: bool) {
        if self.bits < 8 {
            self.byte = self.byte << 1 | u8::from(sda);
        } else {
            let ack = if sda { "-" } else { "+" };
            self.log.push(format!("{:02x}{ack}", self.byte));
            // The master ends a read with no ACK.
            if self.turn == Turn::Gives && sda {
                self.turn = Turn::Rests;
            }
        }
        self.bits += 1;
    }

    /// SCL fell, and the device sets its SDA for the clock to come.
    fn fall(&mut self) -> Option<bool> {
        let low = |level: bool| (!level).then_some(false);
        match self.bits {
            8 => {
                let ack = match self.turn {
                    Turn::Address if self.byte >> 1 == self.address => {
                        let read = self.byte & 1 != 0;
                        self.registers.start(read);
                        self.turn = if read { Turn::Gives } else { Turn::Takes };
                        return Some(false);
                    }
                    Turn::Address => {
                        self.turn = Turn::Rests;
                        false
                    }
                    Turn::Takes => self.registers.write(self.byte),
                    Turn::Rests | Turn::Gives => false,
                };
                ack.then_some(false)
            }
            bits => {
                if bits == 9 {
                    self.bits = 0;
                    if self.turn == Turn::Gives {
                        self.byte = self.registers.read();
                    }
                }
                if self.turn != Turn::Gives {
                    return None;
                }
                // Each rise shifted the byte on by one.
                low(self.byte & 0x80 != 0)
            }
        }
    }
}

impl<R: Registers> Device for Target<R> {
    fn told(&mut self, events: &Events) -> u8 {
        if events.pads != (self.scl, self.sda) {
            return 0xff;
        }
        let mut answer = 0xff;
        for &op in &events.ops {
            match op {
                I2cOp::Start => {
                    self.log.push("start".into());
                    self.turn = Turn::Address;
                }
                I2cOp::Write(byte) => {
                    (self.byte, self.bits) = (byte, 8);
                    let acks = self.fall().is_some();
                    let ack = if acks { "+" } else { "-" };
                    self.log.push(format!("{byte:02x}{ack}"));
                    answer = if acks { 0xfe } else { 0xff };
                }
                I2cOp::Read if self.turn == Turn::Gives => {
                    answer = self.registers.read();
                    self.byte = answer;
                }
                I2cOp::Read => (self.byte, answer) = (0xff, 0xff),
                I2cOp::MasterAck(acks) => {
                    let ack = if acks { "+" } else { "-" };
                    self.log.push(format!("{:02x}{ack}", self.byte));
                    if self.turn == Turn::Gives && !acks {
                        self.turn = Turn::Rests;
                    }
                }
                I2cOp::Stop => {
                    self.log.push("stop".into());
                    self.turn = Turn::Rests;
                }
            }
        }
        answer
    }

    fn see(&mut self, at: Tick, pad: u8, level: bool) -> Vec<Put> {
        let [scl, sda] = self.levels;
        if pad == self.sda {
            self.levels[1] = level;
            if scl && sda != level {
                self.log.push(if sda { "start" } else { "stop" }.into());
                self.turn = if sda { Turn::Address } else { Turn::Rests };
                // A start's own fall of SCL comes before the first bit.
                self.bits = if sda { 10 } else { 0 };
                return vec![(at, self.sda, None)];
            }
        }
        if pad != self.scl || scl == level {
            return Vec::new();
        }
        self.levels[0] = level;
        if self.bits == 10 {
            self.bits = 0;
            return Vec::new();
        }
        if level {
            self.rise(sda);
            return Vec::new();
        }
        let acked = self.bits == 9 && self.turn != Turn::Rests;
        let mut puts = vec![(Tick(at.0 + self.delay), self.sda, self.fall())];
        if acked && self.registers.holds() > 0 {
            puts.push((at, self.scl, Some(false)));
            puts.push((Tick(at.0 + self.registers.holds()), self.scl, None));
        }
        puts
    }
}

/// SDA and SCL, in the order Wire takes them.
pub const PADS: [u8; 2] = [21, 22];

/// Ticks per APB clock, the controller's own.
const APB: u64 = 6;

/// Each transaction on `pads` from its start to its stop, as the ticks since its start, the line
/// and its level.
fn transactions(run: &Wired, [sda, scl]: [u8; 2]) -> Vec<Vec<(u64, u8, bool)>> {
    let mut all: Vec<Vec<(u64, u8, bool)>> = Vec::new();
    let mut start = None;
    let mut clock = true;
    for &(at, pad, level) in &run.changes {
        if pad == scl {
            clock = level;
        } else if pad != sda {
            continue;
        } else if clock && !level && start.is_none() {
            start = Some(at.0);
            all.push(Vec::new());
        }
        if let Some(from) = start {
            all.last_mut().unwrap().push((at.0 - from, pad, level));
        }
        if pad == sda && clock && level {
            start = None;
        }
    }
    all
}

/// An address no device answers, in clocks of two times `half` APB clocks as IDF asks for:
/// `i2c_ll_master_cal_bus_clk` holds a start, waits before a stop and keeps SCL low and high for
/// half a clock each, and moves SDA a quarter after SCL falls.
fn unanswered([sda, scl]: [u8; 2], address: u8, half: u64) -> Vec<(u64, u8, bool)> {
    let half = half * APB;
    let mut changes = vec![(0, sda, false), (half, scl, false)];
    let mut level = false;
    let bits = (0..8).rev().map(|bit| address >> bit & 1 != 0);
    for (n, bit) in (0..).zip(bits.chain([true, false])) {
        let fall = half + 2 * half * n;
        if level != bit {
            changes.push((fall + half / 2, sda, bit));
            level = bit;
        }
        changes.push((fall + half, scl, true));
        changes.push(if n < 9 {
            (fall + 2 * half, scl, false)
        } else {
            (fall + 2 * half, sda, true)
        });
    }
    changes
}

#[test]
fn wire_writes_reads_and_scans() {
    on_both_roms(|rom| {
        let mut memory = Target::new(PADS, 0x50, Memory::new());
        let chip = &mut chip(rom, flash("wire"), &PADS);
        let run = wire(chip, &PADS, &mut [&mut memory], 200);
        let lines = [
            "100000 Hz",
            "scan: 50",
            "wrote 0",
            "stop: 4 bytes, 4 right",
            "repeated start: 4 bytes, 4 right",
            "wrote 0",
            "repeated start: 100 bytes, 100 right",
            "stop: 1 bytes, 1 right",
            "missing: 4 4, read 0",
            "still there: 31 bytes, 31 right",
            "between: 33 bytes, 33 right",
            "done",
        ];
        assert_eq!(run.seen.app(), lines, "{}", rom.name);
        let log = memory.log.join(" ");
        let scan: Vec<String> = (1..127)
            .map(|address| {
                let ack = if address == 0x50 { "+" } else { "-" };
                format!("start {:02x}{ack} stop", address << 1)
            })
            .collect();
        let four = "start a0+ 10+ 10+ 17+ 1e+ 25+ stop start a0+ 10+ stop start a1+ 10+ 17+ 1e+ \
                    25- stop start a0+ 10+ start a1+ 10+ 17+ 1e+ 25- stop start a0+ 64+ 64+ ";
        assert_eq!(
            log.find(&format!("{} {four}", scan.join(" "))),
            Some(0),
            "{log}"
        );
        // The missing device ends each of its transactions at its address.
        assert!(log.contains("64- stop start a2- stop start a2- stop start a3- stop start a0+"));

        let all = transactions(&run, PADS);
        assert_eq!(all[0], unanswered(PADS, 0x02, 400), "at 100 kHz");
        assert_eq!(all[125], unanswered(PADS, 0xfc, 400), "at 100 kHz");
        let missing = unanswered(PADS, 0xa2, 100);
        assert_eq!(
            all.iter().filter(|&one| *one == missing).count(),
            2,
            "at 400 kHz"
        );

        // A write and a read with a start between them. SCL is low for longer only while the
        // driver fills in the next commands, and high for longer only at the second start.
        let scl: Vec<_> = all[129]
            .iter()
            .filter(|change| change.1 == PADS[1])
            .collect();
        let times = |level| {
            let pairs = scl.windows(2).filter(move |pair| pair[0].2 == level);
            pairs.map(|pair| pair[1].0 - pair[0].0)
        };
        let starts = times(true).filter(|&time| time != 400 * APB);
        assert_eq!(starts.collect::<Vec<_>>(), [800 * APB]);
        assert!(times(false).all(|time| time >= 400 * APB));
        assert!(times(false).filter(|&time| time > 400 * APB).count() < 6);
    });
}

/// The buses on `pads`, each SDA and SCL, told by their events, for targets that move SDA as long
/// after SCL falls as a [`Target`] does.
fn tell(chip: &mut Esp32, pads: &[[u8; 2]]) {
    let hold = I2cHold {
        min_low_ps: 300_001,
        target_hold_ps: 300_000,
    };
    chip.hold_i2c(pads.iter().map(|&[sda, scl]| (scl, sda)).collect(), hold);
}

/// Holds a run told by its events to one on edges: every byte and its tick, and every change of a
/// line.
fn same_as_on_edges(told: &Wired, edges: &Wired) {
    assert_eq!(told.seen.app(), edges.seen.app());
    assert_eq!(told.seen.sent, edges.seen.sent);
    let sorted = |changes: &[(Tick, u8, bool)]| {
        let mut changes = changes.to_vec();
        changes.sort();
        changes
    };
    let all = sorted(&[&told.changes[..], &told.lines].concat());
    let on_edges = sorted(&edges.changes);
    let differs = all.iter().zip(&on_edges).position(|(a, b)| a != b);
    if let Some(at) = differs {
        let from = at.saturating_sub(6);
        panic!("{:?}\n{:?}", &all[from..at + 6], &on_edges[from..at + 6]);
    }
    assert_eq!(all.len(), on_edges.len());
    assert!(told.lines.len() * 10 > all.len() * 9);
}

#[test]
fn a_bus_told_by_its_events_is_the_bus_on_its_edges() {
    let start = chip(&ROMS[1], flash("wire"), &PADS);
    let run = |chip: &mut Esp32| {
        let mut memory = Target::new(PADS, 0x50, Memory::new());
        let run = wire(chip, &PADS, &mut [&mut memory], 200);
        (run, memory.log)
    };
    let (edges, on_edges) = run(&mut start.clone());
    let mut chip = start.clone();
    tell(&mut chip, &[PADS]);
    let (told, log) = run(&mut chip);
    assert_eq!(told.seen.app().last().unwrap(), "done");
    assert_eq!(log, on_edges);
    same_as_on_edges(&told, &edges);
}

#[test]
fn a_device_holds_the_clock_and_a_line_is_stuck() {
    on_both_roms(|rom| {
        let nets = [21, 22, 25, 26, 32, 33];
        let mut slow = Target::new(PADS, 0x50, Slow::default());
        let devices: &mut [&mut dyn Device] = &mut [&mut slow, &mut Stuck(25), &mut Stuck(33)];
        let run = wire(
            &mut chip(rom, flash("wireheld"), &nets),
            &nets,
            devices,
            150,
        );
        let lines = run.seen.app();
        let results: Vec<(&str, &str, u32)> = lines[..lines.len() - 1]
            .iter()
            .map(|line| {
                let (what, rest) = line.split_once(": ").unwrap();
                let (error, took) = rest.split_once(" in ").unwrap();
                let took = took.strip_suffix(" us").unwrap();
                (what, error, took.parse().unwrap())
            })
            .collect();
        // Past the 2 ms of `I2C_LL_SCL_WAIT_US_VAL_DEFAULT` the driver gives up.
        let expected = [
            ("not held", "0", 0),
            ("held 100 us", "0", 0),
            ("held 1 ms", "0", 1),
            ("held 5 ms", "4", 2),
            ("let go", "0", 0),
            ("SDA low", "4", 2),
            ("SDA low", "4", 2),
            ("SCL low", "4", 2),
            ("SCL low", "4", 2),
        ];
        let rounded = results
            .iter()
            .map(|&(what, error, us)| (what, error, us / 1000));
        assert_eq!(rounded.collect::<Vec<_>>(), expected, "{}", rom.name);
        assert_eq!(lines.last().unwrap(), "done");
    });
}

const TWO: [[u8; 2]; 3] = [[21, 22], [25, 26], [32, 33]];

/// Runs the sketch with two buses and three devices, in steps no longer than `step` gives.
fn two_buses(chip: &mut Esp32, step: impl FnMut() -> u64) -> Wired {
    let mut memories = TWO.map(|pads| Target::new(pads, 0x50, Memory::new()));
    let mut devices = memories.each_mut().map(|memory| memory as &mut dyn Device);
    wire_split(chip, TWO.as_flattened(), &mut devices, Tick(180 * MS), step)
}

#[test]
fn two_buses_on_pins_that_change() {
    on_both_roms(|rom| {
        let mut chip = chip(rom, flash("wires"), TWO.as_flattened());
        let run = two_buses(&mut chip, || u64::MAX);
        assert_eq!(run.seen.fault(), None);
        let lines = [
            "put 0",
            "put 0",
            "on 21: 9",
            "put 0",
            "on 25: 11",
            "both: 180 220",
            "on 32: 7",
            "done",
        ];
        assert_eq!(run.seen.app(), lines, "{}", rom.name);
    });
}

#[test]
fn two_buses_told_by_their_events_are_the_buses_on_their_edges() {
    let mut start = chip(&ROMS[1], flash("wires"), TWO.as_flattened());
    let edges = two_buses(&mut start.clone(), || u64::MAX);
    tell(&mut start, &TWO);
    let told = two_buses(&mut start.clone(), || u64::MAX);
    same_as_on_edges(&told, &edges);
    for seed in 1..=2 {
        let split = two_buses(&mut start.clone(), random_steps(seed));
        assert!(told == split, "with steps from seed {seed}");
    }
}

#[test]
fn two_buses_run_the_same_in_any_steps() {
    let start = chip(&ROMS[1], flash("wires"), TWO.as_flattened());
    let whole = two_buses(&mut start.clone(), || u64::MAX);
    assert!(matches!(whole.seen.halts.last(), Some(Halt::Change(_))));
    for seed in 1..=2 {
        let split = two_buses(&mut start.clone(), random_steps(seed));
        assert!(whole == split, "with steps from seed {seed}");
    }
}
