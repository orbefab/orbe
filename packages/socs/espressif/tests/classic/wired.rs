//! Devices on the classic ESP32's pads: each sees every level of its nets, and holds a net high or
//! low when it answers.

use std::collections::BTreeMap;

use super::run::{Input, MS, Seen, volts};
use orbe_espressif::esp32::{Esp32, Halt, PadDrive, TICK_HZ, Tick, Transfer};

pub const US: u64 = TICK_HZ / 1_000_000;

/// What a device does to a pad's net from a tick on: a level, or nothing.
pub type Put = (Tick, u8, Option<bool>);

pub trait Device {
    /// The net of `pad` has `level` from `at` on.
    fn see(&mut self, at: Tick, pad: u8, level: bool) -> Vec<Put>;
}

/// The chip's nets, which rest high where nothing else holds them.
struct Nets<'a, 'b> {
    chip: &'a mut Esp32,
    devices: &'a mut [&'b mut dyn Device],
    /// What the chip and each device do to each net.
    chip_drives: [PadDrive; 40],
    holds: Vec<[Option<bool>; 40]>,
    levels: [Option<bool>; 40],
    later: BTreeMap<(Tick, usize), (usize, Put)>,
    changes: Vec<Input>,
}

impl Nets<'_, '_> {
    fn level(&self, pad: u8) -> bool {
        let pad = usize::from(pad);
        let chip = match self.chip_drives[pad] {
            PadDrive::High => Some(true),
            PadDrive::Low => Some(false),
            _ => None,
        };
        let held = self.holds.iter().map(|holds| holds[pad]).chain([chip]);
        let held: Vec<bool> = held.flatten().collect();
        // Of two that disagree the low one wins, as it does on a line with a pull-up.
        match held[..] {
            [] => self.chip_drives[pad] != PadDrive::PullDown,
            _ => !held.contains(&false),
        }
    }

    /// Takes the level of `pad`'s net at `at`, and what the devices answer to it.
    fn settle(&mut self, at: Tick, pad: u8) {
        let level = self.level(pad);
        if self.levels[usize::from(pad)].replace(level) == Some(level) {
            return;
        }
        self.changes.push((at, pad, level));
        self.chip.input(at, pad, level);
        for device in 0..self.devices.len() {
            for put in self.devices[device].see(at, pad, level) {
                if put.0 <= at {
                    self.put(at, device, put);
                } else {
                    let order = self.later.len() + self.changes.len();
                    self.later.insert((put.0, order), (device, put));
                }
            }
        }
    }

    /// Plays a transfer told whole to the devices, and returns what they put on MISO.
    fn play(&mut self, transfer: &Transfer) -> Vec<u8> {
        let pads = transfer.pads;
        let mut miso = vec![0; transfer.out.len()];
        let mut clock = transfer.idle;
        for n in 0..transfer.clocks {
            let at = Tick(transfer.first.0 + n * transfer.period);
            let (byte, shift) = ((n / 8) as usize, 7 - n % 8);
            self.tell(at, pads.mosi, transfer.out[byte] >> shift & 1 != 0);
            for level in [transfer.starts, !transfer.starts] {
                if std::mem::replace(&mut clock, level) != level {
                    self.tell(at, pads.sck, level);
                }
            }
            let level = pads.miso.is_some_and(|pad| self.level(pad));
            miso[byte] |= u8::from(level) << shift;
        }
        if clock != transfer.idle {
            self.tell(transfer.end, pads.sck, transfer.idle);
        }
        miso
    }

    /// Tells every device of a level, and takes what each answers at once.
    fn tell(&mut self, at: Tick, pad: Option<u8>, level: bool) {
        let Some(pad) = pad else {
            return;
        };
        for (device, holds) in self.devices.iter_mut().zip(&mut self.holds) {
            for (_, pad, hold) in device.see(at, pad, level) {
                holds[usize::from(pad)] = hold;
            }
        }
    }

    fn put(&mut self, at: Tick, device: usize, (_, pad, hold): Put) {
        self.holds[device][usize::from(pad)] = hold;
        self.settle(at, pad);
    }
}

/// What a run with devices showed.
#[derive(Clone, Debug, PartialEq)]
pub struct Wired {
    pub seen: Seen,
    /// Each change of a net's level.
    pub changes: Vec<Input>,
}

/// Runs `chip` through `end` with `devices` on `nets`, in steps no longer than `step` gives.
pub fn wire_split(
    chip: &mut Esp32,
    nets: &[u8],
    devices: &mut [&mut dyn Device],
    end: Tick,
    mut step: impl FnMut() -> u64,
) -> Wired {
    let mut chip_drives = [PadDrive::Off; 40];
    for &pad in nets {
        chip_drives[usize::from(pad)] = chip.drive(pad);
    }
    let mut seen = Seen::default();
    let start = chip.tick();
    let mut wires = Nets {
        holds: vec![[None; 40]; devices.len()],
        chip,
        devices,
        chip_drives,
        levels: [None; 40],
        later: BTreeMap::new(),
        changes: Vec::new(),
    };
    nets.iter().for_each(|&pad| wires.settle(start, pad));
    let mut at = start;
    while at < end {
        let next = wires.later.first_key_value();
        let next = next.map_or(end, |(&(when, _), _)| Tick(when.0 - 1).min(end));
        let until = Tick(at.0.saturating_add(step())).min(next);
        match wires.chip.run_until(until) {
            Some(Halt::Change(change)) => {
                seen.halts.push(Halt::Change(change));
                wires.chip_drives[usize::from(change.pad)] = change.drive;
                wires.settle(change.at, change.pad);
                continue;
            }
            Some(Halt::Sample(at, pad)) => {
                wires.chip.sample(pad, volts(at, pad));
                continue;
            }
            Some(Halt::Transfer(_, spi)) => {
                let transfer = wires.chip.transfer(spi).expect("a transfer").clone();
                let miso = wires.play(&transfer);
                wires.chip.answer(spi, &miso);
                continue;
            }
            Some(halt @ Halt::Fault(..)) => {
                seen.halts.push(halt);
                break;
            }
            None => at = until,
        }
        while let Some(first) = wires
            .later
            .first_entry()
            .filter(|e| e.key().0.0 - 1 <= at.0)
        {
            let (&(when, _), &(device, put)) = (first.key(), first.get());
            first.remove();
            wires.put(when, device, put);
        }
    }
    let changes = wires.changes;
    seen.sent = [0, 1, 2].map(|uart| wires.chip.take_sent(uart));
    seen.end = wires.chip.tick();
    Wired { seen, changes }
}

/// Runs `chip` through `ms` with `devices` on `nets`. It uses nothing the model refuses.
pub fn wire(chip: &mut Esp32, nets: &[u8], devices: &mut [&mut dyn Device], ms: u64) -> Wired {
    let run = wire_split(chip, nets, devices, Tick(ms * MS), || u64::MAX);
    assert_eq!(run.seen.fault(), None, "{}", run.seen.text(0));
    run
}
