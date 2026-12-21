//! Bit-banged buses a host holds. A sketch that shifts bytes out by toggling two port pins, a
//! clock and a data pin, as `shiftOut` does, into shift registers that take each clock rise,
//! moves those pins with port stores. A host that knows every part on the two lines is such a
//! shift register arms a bus here, and [`crate::Timeline`] then keeps each store that moves
//! one of the pins between high and low from the pins it shows, so the host solves no edge for
//! it. Each clock rise takes the data pin's level as a bit, after every change on the same
//! cycle, as a solve of both pins at that cycle reads it.
//!
//! A store moves a held pin only from high to low or back, with its port bit, while the clock
//! and data pins are both outputs. Anything else is a drive change as ever: a pin turned into
//! an input, taken by a peripheral, or a clock that moves while the data pin is an input, whose
//! level only the host knows. The core still runs every instruction on its cycle, and reads
//! its own output on `PINx` and in its pin-change and external interrupts, as it does on the
//! edges.
//!
//! The bits gathered since the last record go as one burst at the next halt where a drive
//! changes, on any pin, so a target takes them before that change lands, as it takes the last
//! bits before its latch rises. A burst no change ends goes once its bus has sat
//! [`crate::SPI_IDLE_MS`] past its last held move. At a halt where a drive changes, the data pin
//! shows the level the core left it at, so a clock edge the host sees later reads it there. The
//! clock pin shows its level from before the burst, its idle level, and moves only with a drive
//! change. A drive change on the clock while the core holds it away from the level it shows
//! would show the host a clock edge the bits already carry, or hide one, so the chip refuses it.

use std::collections::VecDeque;

use crate::{PinDrive, SpiBurst};

/// One store's move of a held pin, past what was gathered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Event {
    /// Oscillator cycle.
    at: u64,
    /// Index in [`Bangs::pins`].
    held: usize,
    drive: PinDrive,
    /// The pins kept it from the host. Otherwise it is a drive change the host sees.
    captured: bool,
}

/// A held pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
    pin: u32,
    /// The core's drive, from the reports collected so far.
    tail: PinDrive,
    /// The core's drive as gathered, up to the cycle the timeline reached.
    level: PinDrive,
    /// The index of the shares that a load on the pin draws by, if one does.
    slot: Option<usize>,
}

/// One bus: a clock pin and a data pin.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Bus {
    /// Indices in [`Bangs::pins`] of the clock and the data pin.
    clock: usize,
    data: usize,
    /// The ids of the pins on its targets' latches, which name a burst's `CS`.
    latch: Vec<u32>,
    /// The bits gathered since the last record, oldest first.
    bits: Vec<bool>,
    /// The oscillator cycle of the first held move since the last record.
    start: Option<u64>,
    /// The fewest oscillator cycles between two held moves of the clock since the last record.
    gap: u64,
    /// The oscillator cycle of the last held move of the clock, and of either pin.
    last_clock: Option<u64>,
    last: Option<u64>,
}

impl Bus {
    /// Starts the next burst from its next held move.
    fn restart(&mut self) {
        self.bits.clear();
        self.start = None;
        self.gap = u64::MAX;
        self.last_clock = None;
    }
}

/// What [`Bangs::collect`] makes of a report on a pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Collected {
    /// Not a held pin, or a held pin's drive change, which goes to the host as ever.
    Shown,
    /// A held move, which the host does not see.
    Held,
    /// A drive change on a clock the core holds away from the level the host sees.
    Refused,
}

/// Every bit-banged bus of a chip, and what it gathered.
#[derive(Debug, Default)]
pub(crate) struct Bangs {
    pins: Vec<Held>,
    buses: Vec<Bus>,
    /// Ascending cycle, in the order the core made them within one.
    queue: VecDeque<Event>,
    /// The shares of the loads on held pins, as [`crate::Cpu::hold_shift_spi`] says of its
    /// own, before the first of `changes`.
    shares: [f64; 2],
    /// Each change of `shares` the host still needs: oscillator cycle, and the shares from it.
    changes: Vec<(u64, [f64; 2])>,
    /// The bursts the last halt ended, until the host takes them.
    ended: Vec<SpiBurst>,
}

clone_fields!(Bangs {
    pins,
    buses,
    queue,
    shares,
    changes,
    ended
});

fn level(drive: PinDrive) -> Option<bool> {
    match drive {
        PinDrive::High => Some(true),
        PinDrive::Low => Some(false),
        PinDrive::PullUp | PinDrive::Off => None,
    }
}

impl Bangs {
    /// Holds a bus on clock pin `clock` and data pin `data`, whose targets latch on the pins
    /// `latch`, with each pin's drive now in `drives`. `slots` gives the index of the shares a
    /// load on the clock and on the data pin draws by. A pin already held stays on its bus.
    pub(crate) fn hold(
        &mut self,
        [clock, data]: [u32; 2],
        latch: &[u32],
        slots: [Option<usize>; 2],
        drives: &[PinDrive],
    ) {
        if clock == data || self.index(clock).is_some() || self.index(data).is_some() {
            return;
        }
        for (pin, slot) in [clock, data].into_iter().zip(slots) {
            let drive = drives[pin as usize];
            self.pins.push(Held {
                pin,
                tail: drive,
                level: drive,
                slot,
            });
        }
        let n = self.pins.len();
        self.buses.push(Bus {
            clock: n - 2,
            data: n - 1,
            latch: latch.to_vec(),
            bits: Vec::new(),
            start: None,
            gap: u64::MAX,
            last_clock: None,
            last: None,
        });
    }

    fn index(&self, pin: u32) -> Option<usize> {
        self.pins.iter().position(|held| held.pin == pin)
    }

    /// Whether any bus has a load that draws.
    pub(crate) fn draws(&self) -> bool {
        self.pins.iter().any(|held| held.slot.is_some())
    }

    /// The clock and data pin ids of each bus.
    pub(crate) fn held(&self) -> impl Iterator<Item = [u32; 2]> + '_ {
        (self.buses.iter()).map(|bus| [self.pins[bus.clock].pin, self.pins[bus.data].pin])
    }

    /// The clock and data pin ids of each bus whose pins both drive a level from their port bits
    /// now, as far as the core has run, so a store may move them unseen.
    pub(crate) fn running(&self) -> impl Iterator<Item = [u32; 2]> + '_ {
        self.buses
            .iter()
            .filter(|bus| {
                [bus.clock, bus.data]
                    .iter()
                    .all(|&k| level(self.pins[k].tail).is_some())
            })
            .map(|bus| [self.pins[bus.clock].pin, self.pins[bus.data].pin])
    }

    /// Takes the core's report of `pin` at oscillator cycle `at` to `drive`, `gpio` when a port
    /// store made it. `shown` is the drive the host sees on the pin before it.
    pub(crate) fn collect(
        &mut self,
        at: u64,
        pin: u32,
        drive: PinDrive,
        gpio: bool,
        shown: PinDrive,
    ) -> Collected {
        let Some(held) = self.index(pin) else {
            return Collected::Shown;
        };
        let tail = self.pins[held].tail;
        if tail == drive {
            // A report of the level alone, which an output's drive already gives.
            return Collected::Held;
        }
        let clock_of = self.buses.iter().find(|bus| bus.clock == held);
        let data_level = clock_of.is_none_or(|bus| level(self.pins[bus.data].tail).is_some());
        let captured = gpio && level(tail).is_some() && level(drive).is_some() && data_level;
        if !captured && clock_of.is_some() && tail != shown {
            return Collected::Refused;
        }
        self.pins[held].tail = drive;
        self.queue.push_back(Event {
            at,
            held,
            drive,
            captured,
        });
        if captured {
            Collected::Held
        } else {
            Collected::Shown
        }
    }

    /// Gathers each move at or before `through`: a bit at each held rise of a clock, with its
    /// data pin's level after every move on that cycle, and the shares of the loads, against
    /// `shown`, the drives the host sees. A burst starts at its first held move, unless the bus
    /// then sat `wait` cycles with no bit, as a burst with bits would have ended.
    pub(crate) fn gather(&mut self, through: u64, wait: u64, shown: &[PinDrive]) {
        while let Some(&Event { at, .. }) = self.queue.front().filter(|e| e.at <= through) {
            let mut rose = Vec::new();
            while let Some(event) = self.queue.front().copied().filter(|e| e.at == at) {
                self.queue.pop_front();
                let held = &mut self.pins[event.held];
                let was = held.level;
                held.level = event.drive;
                if !event.captured {
                    continue;
                }
                for (k, bus) in self.buses.iter_mut().enumerate() {
                    if bus.clock != event.held && bus.data != event.held {
                        continue;
                    }
                    if bus.bits.is_empty() && bus.last.is_some_and(|last| at > last + wait) {
                        bus.restart();
                    }
                    bus.start.get_or_insert(at);
                    bus.last = Some(at);
                    if bus.clock == event.held {
                        if let Some(last) = bus.last_clock {
                            bus.gap = bus.gap.min(at - last);
                        }
                        bus.last_clock = Some(at);
                        if was == PinDrive::Low && event.drive == PinDrive::High {
                            rose.push(k);
                        }
                    }
                }
            }
            for k in rose {
                let data = self.buses[k].data;
                let bit = self.pins[data].level == PinDrive::High;
                self.buses[k].bits.push(bit);
            }
            self.share_at(at, shown);
        }
    }

    /// The shares from oscillator cycle `at`, against `shown`: for each load's pin, 1 while the
    /// core drives it high and the host shows it low, -1 the other way, and 0 while they agree.
    pub(crate) fn share_at(&mut self, at: u64, shown: &[PinDrive]) {
        if !self.draws() {
            return;
        }
        let mut shares = [0.0; 2];
        for held in &self.pins {
            let Some(slot) = held.slot else {
                continue;
            };
            if let (Some(core), Some(seen)) = (level(held.level), level(shown[held.pin as usize])) {
                shares[slot] += f64::from(u8::from(core)) - f64::from(u8::from(seen));
            }
        }
        let last = self.changes.last().map_or(self.shares, |&(_, s)| s);
        if shares == last {
            return;
        }
        match self.changes.last_mut() {
            Some(change) if change.0 >= at => change.1 = shares,
            _ => self.changes.push((at, shares)),
        }
    }

    /// The oscillator cycle the first bus goes idle at: `wait` cycles past a held move with no
    /// held move of its own since, once it has a bit, gathered or not. Every held move up to
    /// the core's cycle is known, so once the core is past the cycle this gives, it is where
    /// the bus goes idle, however the runs were split.
    pub(crate) fn idle_end(&self, wait: u64) -> Option<u64> {
        self.buses
            .iter()
            .filter_map(|bus| self.idle(bus, wait))
            .min()
    }

    fn idle(&self, bus: &Bus, wait: u64) -> Option<u64> {
        let mut last = bus.last;
        let mut bits = !bus.bits.is_empty();
        let queued = (self.queue.iter())
            .filter(|e| e.captured && (e.held == bus.clock || e.held == bus.data));
        for event in queued {
            if bits && last.is_some_and(|last| event.at > last + wait) {
                break;
            }
            last = Some(event.at);
            // A held move of a clock to high is a rise, from the low it held.
            bits |= event.held == bus.clock && event.drive == PinDrive::High;
        }
        bits.then_some(last? + wait)
    }

    /// Ends the burst of each bus with bits at a halt at `at` where a drive changed, `moved`,
    /// or where `idle` cycles of waiting ran out. `before` and `after` are the drives the host
    /// sees before and after that halt's changes. Whether any burst ended.
    pub(crate) fn end(
        &mut self,
        at: u64,
        moved: bool,
        wait: u64,
        before: &[PinDrive],
        after: &[PinDrive],
    ) -> bool {
        let idle: Vec<bool> = (self.buses.iter())
            .map(|bus| self.idle(bus, wait) == Some(at))
            .collect();
        let mut ended = false;
        for (bus, idle) in self.buses.iter_mut().zip(idle) {
            if bus.bits.is_empty() {
                if moved {
                    bus.restart();
                }
                continue;
            }
            if !(moved || idle) {
                continue;
            }
            let lead = bus.bits.len() % 8;
            let pack = |bits: &[bool]| bits.iter().fold(0u8, |acc, &bit| acc << 1 | u8::from(bit));
            let data = bus.bits[lead..].chunks(8).map(pack).collect();
            let cs = (bus.latch.iter().copied()).find(|&pin| before[pin as usize] == PinDrive::Low);
            // A bit takes a rise and a fall of the clock, each at least the shortest move apart,
            // and a lone rise is taken at the fastest a port pin moves.
            let half = if bus.gap == u64::MAX { 1 } else { bus.gap };
            self.ended.push(SpiBurst {
                cs,
                data,
                start: bus.start.unwrap_or(at),
                end: at,
                byte_cycles: 16 * half,
                released: cs.is_some_and(|pin| after[pin as usize] != PinDrive::Low),
                lead: (lead > 0).then(|| (lead as u8, pack(&bus.bits[..lead]))),
                bang: Some([self.pins[bus.clock].pin, self.pins[bus.data].pin]),
            });
            bus.restart();
            ended = true;
        }
        ended
    }

    /// At a halt where a drive changed, shows each data pin at the level the core left it, in
    /// `drives`.
    pub(crate) fn show_data(&self, drives: &mut [PinDrive]) {
        for bus in &self.buses {
            let held = &self.pins[bus.data];
            let pin = held.pin as usize;
            if level(drives[pin]).is_some() && level(held.level).is_some() {
                drives[pin] = held.level;
            }
        }
    }

    /// The bursts the last halt ended, once.
    pub(crate) fn take_ended(&mut self) -> std::vec::Drain<'_, SpiBurst> {
        self.ended.drain(..)
    }

    pub(crate) fn clear_ended(&mut self) {
        self.ended.clear();
    }

    pub(crate) fn has_ended(&self) -> bool {
        !self.ended.is_empty()
    }

    /// The shares before the first change it keeps, and each change, ascending.
    pub(crate) fn shares(&self) -> ([f64; 2], &[(u64, [f64; 2])]) {
        (self.shares, &self.changes)
    }

    /// Drops the changes of the shares at or before oscillator cycle `through`.
    pub(crate) fn forget_shares(&mut self, through: u64) {
        let due = self.changes.partition_point(|&(at, _)| at <= through);
        if let Some(&(_, shares)) = self.changes[..due].last() {
            self.shares = shares;
        }
        self.changes.drain(..due);
    }
}
