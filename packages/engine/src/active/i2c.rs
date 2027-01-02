//! The host's I2C target engine on SCL and SDA. It matches the 7-bit address its device
//! declares, drives SDA low for an ACK and for a zero bit of a read, and releases SDA otherwise.
//! It never drives SCL. The device sees transfers and bytes, through [`Target`].
//!
//! A bit is sampled on the target's own SCL rise. SDA moves [`DATA_HOLD_PS`] after the
//! target's own SCL fall. The image is unchanged at the input.

/// 300 ns, this model's choice. UM10204 Rev. 7.0 Table 11 gives `tHD;DAT` a minimum of 0 for
/// an I2C device. Note [2] on that row says SCL must cross 0.3 VDD before SDA changes. The
/// 300 ns figure in that table is `tf`. `tSU;DAT` is 250 ns, 100 ns and 50 ns. Fast-mode Plus
/// `tVD;DAT` max is 0.45 us. This hold clears the fall note with margin and stays inside
/// `tVD;DAT` for every mode. The target needs SCL low for more than this.
pub(crate) const DATA_HOLD_PS: u64 = 300_000;

use orbe_model::{Ack, Dir, Drive, I2cTarget, Talk, Time};

use super::native::{Env, Hosting, Port};
use crate::diagnostic::ProtocolRule;
use crate::link::{Answers, LinkRow, RecordKind};
use orbe_mcu::{I2cEdge, I2cOp, I2cSent};

/// Where a target stands in a transfer that comes as records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rec {
    Idle,
    Address,
    Write,
    /// It sends, the byte it is in or none after an ACK.
    Read(Option<u8>),
}

/// When the START of a record with these `edges` fell on SDA: the fall that SCL's next edge follows
/// with a fall, since SDA moves for a bit only while SCL is low.
fn started(edges: &[I2cEdge]) -> Option<Time> {
    let scl_falls_next =
        |k: usize| (edges[k..].iter().find(|edge| edge.scl)).is_some_and(|e| !e.high);
    let start = |&(k, edge): &(usize, &I2cEdge)| !edge.scl && !edge.high && scl_falls_next(k);
    (edges.iter().enumerate().rev().find(start)).map(|(_, edge)| edge.at)
}

/// The bus a device declares: its address, and which of its watches are SCL, SDA and the pin
/// that holds the bus in reset while it reads low.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bus {
    pub(crate) address: u8,
    pub(crate) scl: usize,
    pub(crate) sda: usize,
    pub(crate) reset: Option<usize>,
    /// The watch of the pin that picks the address, and the address while it reads high. None
    /// keeps `address`.
    pub(crate) address_high: Option<(usize, u8)>,
    /// Watches that read high while the target's supplies are up. Any one low holds the bus as
    /// in reset, so a target that loses its supply releases SDA at once.
    pub(crate) power: &'static [usize],
}

impl Bus {
    /// The address it answers, with `high` the level of a watch.
    pub(crate) fn answers(&self, high: impl Fn(usize) -> bool) -> u8 {
        match self.address_high {
            Some((pin, address)) if high(pin) => address,
            _ => self.address,
        }
    }
}

/// What the engine calls for the bytes: a device's [`I2cTarget`], or a test's recorder.
pub(crate) trait Target {
    /// Whether the target answers its address. One that does not leaves the address
    /// unacknowledged, and the engine calls nothing else for that transfer.
    fn awake(&mut self) -> bool {
        true
    }
    /// The address matched, to write to the target or to read from it.
    fn start(&mut self, at: Time, dir: Dir);
    /// The eighth SCL rise of a write delivered `byte`.
    fn write(&mut self, at: Time, byte: u8) -> Ack;
    /// The SCL fall after an address ACK, or after a master ACK that asked for another byte.
    fn read(&mut self, at: Time) -> u8;
    /// The master's ACK or NACK rise during a read. `more` is true when the master asked for
    /// another byte. [`Target::read`] of that byte runs on the following fall.
    fn master_ack(&mut self, at: Time, more: bool);
    /// A STOP, from any phase.
    fn stop(&mut self, at: Time);
    /// The master talked to the target while the pin that holds its bus in reset was low.
    fn talked_while_held(&mut self, _at: Time, _talk: Talk) {}
    /// The master sent the address of [`Engine::beside`].
    fn talked_beside(&mut self, _at: Time) {}
}

/// A device's calls in one landing, in the environment they read.
struct Calls<'a, D> {
    dev: &'a mut Hosting<D>,
    env: Env<'a>,
}

impl<D: I2cTarget> Target for Calls<'_, D> {
    fn awake(&mut self) -> bool {
        self.dev
            .call(self.env, Time::ZERO, |device, _cx| device.awake())
    }

    fn start(&mut self, at: Time, dir: Dir) {
        self.dev
            .call(self.env, at, |device, cx| device.start(cx, at, dir));
    }

    fn write(&mut self, at: Time, byte: u8) -> Ack {
        self.dev
            .call(self.env, at, |device, cx| device.write(cx, at, byte))
    }

    fn read(&mut self, at: Time) -> u8 {
        self.dev
            .call(self.env, at, |device, cx| device.read(cx, at))
    }

    fn master_ack(&mut self, at: Time, more: bool) {
        self.dev
            .call(self.env, at, |device, cx| device.master_ack(cx, at, more));
    }

    fn stop(&mut self, at: Time) {
        self.dev
            .call(self.env, at, |device, cx| device.stop(cx, at));
    }

    fn talked_while_held(&mut self, at: Time, talk: Talk) {
        self.dev.call(self.env, at, |device, cx| {
            device.talked_while_held(cx, at, talk)
        });
    }

    fn talked_beside(&mut self, at: Time) {
        self.dev
            .call(self.env, at, |device, cx| device.talked_beside(cx, at));
    }
}

/// The least clocks in one hold that are a transfer: one byte.
const TRANSFER_CLOCKS: u32 = 8;
/// The least clocks in a row with no START that are SPI: an address byte and a data byte. A
/// master that frees a stuck I2C bus sends 9 (UM10204 §3.1.16).
const SPI_CLOCKS: u32 = 16;

/// What the target hears on its pins while the pin that holds its bus in reset is low, with its
/// supplies up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Held {
    /// The pin is low now.
    now: bool,
    /// The pin has been high since the supplies came up, so its next fall is the master's.
    was_high: bool,
    /// The master pulled the pin low for this hold.
    pulled: bool,
    /// The clocks of this hold, and those since the last START or STOP outside a transfer.
    clocks: u32,
    bare: u32,
    /// Between a START and a STOP.
    in_transfer: bool,
    /// The address bits after a START, and how many are still to come.
    address: Option<(u8, u8)>,
    addressed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recv {
    Address,
    Data,
}

/// What follows the address ACK.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    Write,
    Read,
    Idle,
}

/// `left` counts bits still to sample. `bit` is the bit index currently on the wire, 7 first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Recv {
        kind: Recv,
        shifter: u8,
        left: u8,
    },
    /// The byte is in. The next SCL fall drives the ACK.
    DriveAck {
        ack: bool,
        next: Next,
    },
    /// The ACK level is on the wire. The next SCL fall ends it.
    HoldAck {
        next: Next,
    },
    /// `bit` of `byte` is on the wire. The next SCL fall ends it.
    HoldBit {
        byte: u8,
        bit: u8,
    },
    /// SDA is released. The next SCL rise is the master's ACK.
    SampleAck,
    /// The master's ACK has been sampled. The next SCL fall starts another byte or stops.
    AfterAck {
        cont: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    Level {
        at: Time,
        low: bool,
    },
    ResetRelease {
        at: Time,
    },
    /// Its pad takes over the low it held in a transfer of records that was cut off.
    Hold {
        at: Time,
    },
}

impl Pending {
    fn at(self) -> Time {
        match self {
            Pending::Level { at, .. } | Pending::ResetRelease { at } | Pending::Hold { at } => at,
        }
    }

    fn low(self) -> bool {
        match self {
            Pending::Level { low, .. } => low,
            Pending::ResetRelease { .. } => false,
            Pending::Hold { .. } => true,
        }
    }

    fn forced(self) -> bool {
        matches!(self, Pending::ResetRelease { .. } | Pending::Hold { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Engine {
    bus: Bus,
    /// The address it answered at the last input, by [`Bus::address_high`].
    address: u8,
    phase: Phase,
    seen: bool,
    in_reset: bool,
    scl: bool,
    sda: bool,
    /// Whether SDA is driven low now.
    sda_low: bool,
    /// Drive SDA low, or release it, at this time.
    due: Option<Pending>,
    /// What comes due after a [`Pending::Hold`].
    after_hold: Option<Pending>,
    sda_blocked_at: Option<Time>,
    release_on_fall: bool,
    rec: Rec,
    /// When its supplies came up or its reset ended, until it hears a START in a record.
    up: Option<Time>,
    held: Held,
    /// The address of a chip on the target's module that nothing models. The target hears of a
    /// call to it, and nothing acknowledges it.
    beside: Option<u8>,
    /// Whether this target acknowledged its address at least once in the run.
    answered: bool,
}

impl Engine {
    pub(crate) const fn new(bus: Bus) -> Engine {
        Engine {
            bus,
            address: bus.address,
            phase: Phase::Idle,
            seen: false,
            in_reset: false,
            scl: true,
            sda: true,
            sda_low: false,
            due: None,
            after_hold: None,
            sda_blocked_at: None,
            release_on_fall: false,
            rec: Rec::Idle,
            up: None,
            held: Held {
                now: false,
                was_high: false,
                pulled: false,
                clocks: 0,
                bare: 0,
                in_transfer: false,
                address: None,
                addressed: false,
            },
            beside: None,
            answered: false,
        }
    }

    pub(crate) const fn beside(self, address: Option<u8>) -> Engine {
        Engine {
            beside: address,
            ..self
        }
    }

    /// Follows the pins while the reset pin holds the bus, before [`Engine::edge`] takes the
    /// same levels, and tells the device when the master talked to it. `held` is whether the pin
    /// is low, or `None` while the supplies are down.
    fn overhear(
        &mut self,
        at: Time,
        scl: bool,
        sda: bool,
        held: Option<bool>,
        dev: &mut impl Target,
    ) {
        let before = self.held;
        match held {
            None => self.held = Held::default(),
            Some(false) => {
                self.held = Held {
                    was_high: true,
                    ..Held::default()
                };
                if before.pulled && !before.addressed && before.clocks >= TRANSFER_CLOCKS {
                    dev.talked_while_held(at, Talk::Spi);
                }
            }
            Some(true) if !before.now => {
                self.held = Held {
                    now: true,
                    pulled: before.was_high,
                    ..Held::default()
                };
            }
            Some(true) if scl && self.scl && sda != self.sda => {
                // SDA fell for a START, or rose for a STOP.
                self.held.in_transfer = !sda;
                self.held.address = (!sda).then_some((0, 8));
                self.held.bare = 0;
            }
            Some(true) if scl && !self.scl => {
                self.held.clocks += 1;
                if !self.held.in_transfer {
                    self.held.bare += 1;
                    if self.held.bare == SPI_CLOCKS {
                        dev.talked_while_held(at, Talk::Spi);
                    }
                }
                if let Some((bits, left)) = self.held.address {
                    let bits = bits << 1 | u8::from(sda);
                    self.held.address = (left > 1).then_some((bits, left - 1));
                    if left == 1 && bits >> 1 == self.address {
                        self.held.addressed = true;
                        dev.talked_while_held(at, Talk::Address);
                    }
                }
            }
            Some(true) => {}
        }
    }

    /// Takes the bus events of one record at `at`, its end, with the same calls of `dev` the
    /// pin-level engine makes for those events, and returns what this target drives on SDA at
    /// the record's end: 0 for the ACK of an address or a written byte, or the byte read. A
    /// target held in reset, or whose own `SCL` or `SDA` does not read the line's released
    /// level as high, takes nothing, as it would see no edge on the pins.
    fn take_ops(&mut self, at: Time, ops: &[I2cOp], dev: &mut impl Target) -> Option<u8> {
        if self.in_reset || !(self.scl && self.sda) {
            self.rec = Rec::Idle;
            let own = |pair: &[I2cOp]| matches!(pair, [I2cOp::Start, I2cOp::Write(byte)] if byte >> 1 == self.address);
            if self.held.now && self.scl && self.sda && ops.windows(2).any(own) {
                self.held.addressed = true;
                dev.talked_while_held(at, Talk::Address);
            }
            return None;
        }
        let mut answer = None;
        for &op in ops {
            match op {
                I2cOp::Start => {
                    self.phase = Phase::Idle;
                    self.rec = Rec::Address;
                }
                I2cOp::Write(byte) => match self.rec {
                    Rec::Address => {
                        let address = byte >> 1;
                        let read = byte & 1 == 1;
                        let matched = self.matches(at, address, dev);
                        self.rec = if !matched {
                            Rec::Idle
                        } else if read {
                            dev.start(at, Dir::Read);
                            Rec::Read(None)
                        } else {
                            dev.start(at, Dir::Write);
                            Rec::Write
                        };
                        if matched {
                            answer = Some(0x00);
                        }
                    }
                    Rec::Write => {
                        if dev.write(at, byte) == Ack::Yes {
                            answer = Some(0x00);
                        } else {
                            self.rec = Rec::Idle;
                        }
                    }
                    Rec::Idle | Rec::Read(_) => {}
                },
                I2cOp::Read => {
                    if let Rec::Read(_) = self.rec {
                        answer = Some(dev.read(at));
                        self.rec = Rec::Read(answer);
                    }
                }
                I2cOp::MasterAck(more) => {
                    if let Rec::Read(_) = self.rec {
                        dev.master_ack(at, more);
                        self.rec = if more { Rec::Read(None) } else { Rec::Idle };
                    }
                }
                I2cOp::Stop => {
                    self.rec = Rec::Idle;
                    dev.stop(at);
                }
                I2cOp::ToPins { clocks, bits } => {
                    self.phase = self.on_pins(clocks, bits);
                    self.rec = Rec::Idle;
                }
                I2cOp::Cut {
                    clocks,
                    bits,
                    sda,
                    low,
                    fell,
                    ..
                } => {
                    self.phase = self.on_pins(clocks, bits);
                    let mine = self.rec != Rec::Idle;
                    self.rec = Rec::Idle;
                    self.cut_off(at, (fell, sda), (low, mine), dev);
                }
            }
        }
        answer
    }

    /// The master lets both lines go at `at`, inside a transfer of records, with this target in its
    /// phase for the clocks so far. The lines read as `(fell, sda)` of [`I2cOp::Cut`] until then,
    /// and SDA low where a target held it, this one if `mine`. From here it stands as its pins
    /// would have left it.
    fn cut_off(
        &mut self,
        at: Time,
        (fell, sda): (Option<Time>, bool),
        (low, mine): (bool, bool),
        dev: &mut impl Target,
    ) {
        (self.sda_low, self.due) = (low && mine, None);
        if let Some(fell) = fell {
            if let Phase::Recv { .. } = self.phase {
                self.want(fell, false);
            }
            self.on_fall(fell, dev);
        }
        // A change that came due before `at` is in `low`.
        self.due = self.due.filter(|due| due.at() >= at);
        self.note(fell.is_none(), sda && !low);
        self.edge(at, true, !low, false, dev);
        // Its pad moves 1 ps later at the soonest, as after any input, and what is due then after it.
        let [next, after] = [1, 2].map(|ps| Time::from_ps(at.as_ps() + ps));
        if let Some(Pending::Level { at, .. }) = &mut self.due {
            *at = after.max(*at);
        }
        if std::mem::take(&mut self.sda_low) {
            self.after_hold = self.due.replace(Pending::Hold { at: next });
        }
    }

    /// Whether the target answers the `address` the master sent.
    fn matches(&mut self, at: Time, address: u8, dev: &mut impl Target) -> bool {
        if self.beside == Some(address) {
            dev.talked_beside(at);
        }
        let ok = address == self.address && dev.awake();
        self.answered |= ok;
        ok
    }

    /// Whether it came up after the START in `sent`, so it has not heard it, as on its pins.
    fn missed(&mut self, sent: &I2cSent) -> bool {
        if sent.ops.contains(&I2cOp::Start)
            && let Some(up) = self.up
        {
            let missed = started(&sent.edges).is_some_and(|start| start < up);
            self.up = missed.then_some(up);
            return missed;
        }
        false
    }

    /// Where it stands on its pins in a transfer of records, `clocks` into a byte of `bits`.
    fn on_pins(&self, clocks: u8, bits: u8) -> Phase {
        let (kind, next) = match self.rec {
            Rec::Idle => return Phase::Idle,
            Rec::Read(Some(byte)) => {
                return Phase::HoldBit {
                    byte,
                    bit: 8 - clocks,
                };
            }
            Rec::Address => (Recv::Address, Next::Idle),
            Rec::Write => (Recv::Data, Next::Write),
            Rec::Read(None) => (Recv::Address, Next::Read),
        };
        match clocks {
            9 => Phase::HoldAck { next },
            8 => Phase::DriveAck { ack: true, next },
            _ => Phase::Recv {
                kind,
                shifter: bits,
                left: 8 - clocks,
            },
        }
    }

    pub(crate) fn due_at(self) -> Option<Time> {
        self.due.map(Pending::at)
    }

    /// Applies the drive due at `at` and reports whether SDA is driven low afterwards.
    pub(crate) fn take_due(&mut self, at: Time) -> Option<bool> {
        let pending = self.due?;
        if pending.at() != at {
            return None;
        }
        self.due = self.after_hold.take();
        let low = pending.low();
        if !pending.forced() && self.scl && low != self.sda_low {
            if self.sda_blocked_at.is_none() {
                self.sda_blocked_at = Some(at);
            }
            self.phase = Phase::Idle;
            if self.sda_low {
                self.release_on_fall = true;
            }
            return None;
        }
        self.sda_low = low;
        Some(low)
    }

    pub(crate) fn edge(
        &mut self,
        at: Time,
        scl: bool,
        sda: bool,
        reset: bool,
        dev: &mut impl Target,
    ) {
        if reset {
            if !self.in_reset {
                self.phase = Phase::Idle;
                self.rec = Rec::Idle;
                self.release_on_fall = false;
                self.release_anyway(at);
            }
            self.in_reset = true;
            self.note(scl, sda);
            return;
        }
        let left_reset = self.in_reset;
        self.in_reset = false;
        if left_reset {
            self.up = Some(at);
        }
        if !self.seen || left_reset {
            self.note(scl, sda);
            return;
        }
        let scl_rose = scl && !self.scl;
        let scl_fell = !scl && self.scl;
        let sda_fell = !sda && self.sda;
        let sda_rose = sda && !self.sda;
        self.note(scl, sda);
        if self.scl && sda_fell {
            self.phase = Phase::Recv {
                kind: Recv::Address,
                shifter: 0,
                left: 8,
            };
            self.want(at, false);
        } else if self.scl && sda_rose {
            self.phase = Phase::Idle;
            self.want(at, false);
            dev.stop(at);
        } else if scl_rose {
            self.on_rise(at, dev);
        } else if scl_fell {
            self.on_fall(at, dev);
        }
    }

    fn note(&mut self, scl: bool, sda: bool) {
        self.seen = true;
        self.scl = scl;
        self.sda = sda;
    }

    fn on_rise(&mut self, at: Time, dev: &mut impl Target) {
        match self.phase {
            Phase::Recv {
                kind,
                shifter,
                left,
            } => {
                let shifter = (shifter << 1) | u8::from(self.sda);
                let left = left - 1;
                if left > 0 {
                    self.phase = Phase::Recv {
                        kind,
                        shifter,
                        left,
                    };
                    return;
                }
                self.phase = match kind {
                    Recv::Address => {
                        let address = shifter >> 1;
                        let read = shifter & 1 == 1;
                        let matched = self.matches(at, address, dev);
                        let next = if !matched {
                            Next::Idle
                        } else if read {
                            dev.start(at, Dir::Read);
                            Next::Read
                        } else {
                            dev.start(at, Dir::Write);
                            Next::Write
                        };
                        Phase::DriveAck { ack: matched, next }
                    }
                    Recv::Data => {
                        let ack = dev.write(at, shifter) == Ack::Yes;
                        Phase::DriveAck {
                            ack,
                            next: if ack { Next::Write } else { Next::Idle },
                        }
                    }
                };
            }
            Phase::SampleAck => {
                if self.sda_low {
                    self.phase = Phase::Idle;
                } else {
                    let ack = !self.sda;
                    self.phase = Phase::AfterAck { cont: ack };
                    dev.master_ack(at, ack);
                }
            }
            Phase::Idle
            | Phase::DriveAck { .. }
            | Phase::HoldAck { .. }
            | Phase::HoldBit { .. }
            | Phase::AfterAck { .. } => {}
        }
    }

    fn on_fall(&mut self, at: Time, dev: &mut impl Target) {
        if self.release_on_fall {
            self.release_on_fall = false;
            self.want(at, false);
        }
        match self.phase {
            Phase::DriveAck { ack, next } => {
                self.want(at, ack);
                self.phase = Phase::HoldAck { next };
            }
            Phase::HoldAck { next, .. } => self.begin(at, next, dev),
            Phase::HoldBit { byte, bit } if bit > 0 => {
                let bit = bit - 1;
                self.drive_bit(at, byte, bit);
                self.phase = Phase::HoldBit { byte, bit };
            }
            Phase::HoldBit { .. } => {
                self.want(at, false);
                self.phase = Phase::SampleAck;
            }
            Phase::AfterAck { cont: true } => self.begin(at, Next::Read, dev),
            Phase::AfterAck { cont: false } => {
                self.want(at, false);
                self.phase = Phase::Idle;
            }
            Phase::Idle | Phase::Recv { .. } | Phase::SampleAck => {}
        }
    }

    fn begin(&mut self, at: Time, next: Next, dev: &mut impl Target) {
        match next {
            Next::Write => {
                self.want(at, false);
                self.phase = Phase::Recv {
                    kind: Recv::Data,
                    shifter: 0,
                    left: 8,
                };
            }
            Next::Read => {
                let byte = dev.read(at);
                self.drive_bit(at, byte, 7);
                self.phase = Phase::HoldBit { byte, bit: 7 };
            }
            Next::Idle => {
                self.want(at, false);
                self.phase = Phase::Idle;
            }
        }
    }

    fn drive_bit(&mut self, at: Time, byte: u8, bit: u8) {
        self.want(at, (byte >> bit) & 1 == 0);
    }

    fn want(&mut self, at: Time, low: bool) {
        let effective = self.due.map(Pending::low).unwrap_or(self.sda_low);
        if effective == low {
            return;
        }
        let Some(at) = at.as_ps().checked_add(DATA_HOLD_PS) else {
            return;
        };
        self.due = Some(Pending::Level {
            at: Time::from_ps(at),
            low,
        });
    }

    fn release_anyway(&mut self, at: Time) {
        if let Some(pending) = self.due {
            if !pending.low() {
                self.due = Some(Pending::ResetRelease { at: pending.at() });
                return;
            }
        } else if !self.sda_low {
            return;
        }
        let Some(at) = at.as_ps().checked_add(DATA_HOLD_PS) else {
            return;
        };
        self.due = Some(Pending::ResetRelease {
            at: Time::from_ps(at),
        });
    }
}

/// SDA, the one pin the engine drives.
impl<D: I2cTarget> Port<D> for Engine {
    const PINS: usize = 1;

    fn i2c_bus(&self) -> Option<Bus> {
        Some(self.bus)
    }

    fn i2c_answered(&self) -> bool {
        self.answered
    }

    fn drive(&self, image: &mut [Drive]) {
        image[0] = if self.sda_low { Drive::Low } else { Drive::Off };
    }

    fn due_at(&self) -> Option<Time> {
        Engine::due_at(*self)
    }

    fn take_due(&mut self, _dev: &mut Hosting<D>, _env: Env<'_>, at: Time) -> bool {
        Engine::take_due(self, at);
        false
    }

    fn input(&mut self, dev: &mut Hosting<D>, env: Env<'_>, at: Time, levels: &[bool]) {
        let Bus {
            scl,
            sda,
            reset,
            power,
            ..
        } = self.bus;
        self.address = self.bus.answers(|pin| levels[pin]);
        let held = reset.is_some_and(|pin| !levels[pin]);
        let off = power.iter().any(|&pin| !levels[pin]);
        let dev = &mut Calls { dev, env };
        if reset.is_some() {
            self.overhear(at, levels[scl], levels[sda], (!off).then_some(held), dev);
        }
        self.edge(at, levels[scl], levels[sda], held || off, dev);
    }

    fn broke(&self, found: &mut Vec<(ProtocolRule, Time)>) {
        found.extend(
            self.sda_blocked_at
                .map(|at| (ProtocolRule::SdaWhileSclHigh, at)),
        );
    }

    fn take_records(
        &mut self,
        dev: &mut Hosting<D>,
        env: Env<'_>,
        at: Time,
        records: &[LinkRow],
        answers: &mut Answers,
    ) {
        for row in records {
            let RecordKind::I2c { i2c, .. } = &row.record.kind else {
                continue;
            };
            if self.missed(i2c) {
                continue;
            }
            let answer = self.take_ops(at, &i2c.ops, &mut Calls { dev, env });
            if let Some(byte) = answer
                && i2c.reads()
            {
                answers.drive(row, 0, byte);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Ev {
        StartWrite,
        StartRead,
        Write(u8),
        Read(u8),
        MasterAck(bool),
        Stop,
        Held(Talk),
    }

    struct Dev {
        events: Vec<Ev>,
        mem: [u8; 256],
        pointer: u8,
        set_pointer: bool,
        nack: Option<u8>,
    }

    impl Dev {
        fn new() -> Dev {
            let mut dev = Dev {
                events: Vec::new(),
                mem: [0; 256],
                pointer: 0,
                set_pointer: false,
                nack: None,
            };
            dev.mem[0xA7] = 0xB4;
            dev
        }
    }

    impl Target for Dev {
        fn start(&mut self, _at: Time, dir: Dir) {
            match dir {
                Dir::Write => {
                    self.events.push(Ev::StartWrite);
                    self.set_pointer = true;
                }
                Dir::Read => self.events.push(Ev::StartRead),
            }
        }

        fn write(&mut self, _at: Time, byte: u8) -> Ack {
            self.events.push(Ev::Write(byte));
            if self.set_pointer {
                self.pointer = byte;
                self.set_pointer = false;
                return Ack::Yes;
            }
            if self.nack == Some(self.pointer) {
                return Ack::No;
            }
            self.mem[usize::from(self.pointer)] = byte;
            self.pointer = self.pointer.wrapping_add(1);
            Ack::Yes
        }

        fn read(&mut self, _at: Time) -> u8 {
            let byte = self.mem[usize::from(self.pointer)];
            self.pointer = self.pointer.wrapping_add(1);
            self.events.push(Ev::Read(byte));
            byte
        }

        fn master_ack(&mut self, _at: Time, more: bool) {
            self.events.push(Ev::MasterAck(more));
        }

        fn stop(&mut self, _at: Time) {
            self.events.push(Ev::Stop);
        }

        fn talked_while_held(&mut self, _at: Time, talk: Talk) {
            self.events.push(Ev::Held(talk));
        }
    }

    /// A target at 0x15 with a reset pin and a supply, whose pins a test sets by hand.
    struct Pins {
        engine: Engine,
        dev: Dev,
        t: u64,
        held: bool,
        off: bool,
    }

    impl Pins {
        /// Powered, with SCL and SDA high and the reset pin low from the start or high.
        fn new(held: bool) -> Pins {
            let mut pins = Pins {
                engine: Engine::new(Bus {
                    address: 0x15,
                    scl: 0,
                    sda: 1,
                    reset: Some(2),
                    address_high: None,
                    power: &[3],
                }),
                dev: Dev::new(),
                t: 0,
                held,
                off: false,
            };
            pins.set(true, true);
            pins
        }

        fn set(&mut self, scl: bool, sda: bool) {
            self.t += 1_000_000;
            let at = Time::from_ps(self.t);
            let held = (!self.off).then_some(self.held);
            self.engine.overhear(at, scl, sda, held, &mut self.dev);
            let reset = self.held || self.off;
            self.engine.edge(at, scl, sda, reset, &mut self.dev);
        }

        fn hold(&mut self, held: bool) {
            self.held = held;
            let (scl, sda) = (self.engine.scl, self.engine.sda);
            self.set(scl, sda);
        }

        /// `count` clocks from SCL low, with SDA moving only while SCL is low.
        fn clocks(&mut self, bits: impl Iterator<Item = bool>) {
            for bit in bits {
                self.set(false, bit);
                self.set(true, bit);
            }
        }

        fn address(&mut self, address: u8) {
            self.set(true, true);
            self.set(true, false);
            let byte = address << 1;
            self.clocks(
                (0..8)
                    .rev()
                    .map(|shift| byte >> shift & 1 == 1)
                    .chain([true]),
            );
            self.set(false, false);
            self.set(true, false);
            self.set(true, true);
        }
    }

    #[test]
    fn a_held_target_tells_its_address_from_spi_and_from_silence() {
        let own = [Ev::Held(Talk::Address)];
        let spi = [Ev::Held(Talk::Spi)];

        // Nothing talked to it.
        let mut idle = Pins::new(true);
        idle.set(true, true);
        assert_eq!(idle.dev.events, []);

        // Its own address, and another's.
        let mut addressed = Pins::new(true);
        addressed.address(0x15);
        assert_eq!(addressed.dev.events, own);
        let mut other = Pins::new(true);
        other.address(0x16);
        other.address(0x50);
        assert_eq!(other.dev.events, []);

        // A bus clear is nine clocks, and two bytes with no START are SPI.
        let mut clear = Pins::new(true);
        clear.clocks([true; 9].into_iter());
        clear.address(0x16);
        assert_eq!(clear.dev.events, []);
        let mut tied = Pins::new(true);
        tied.set(false, false);
        tied.clocks((0..16).map(|k| k % 3 == 0));
        assert_eq!(tied.dev.events, spi);

        // One byte between a fall and a rise of the pin is SPI too.
        let mut framed = Pins::new(false);
        framed.set(false, false);
        framed.hold(true);
        framed.clocks((0..8).map(|k| k % 3 == 0));
        assert_eq!(framed.dev.events, []);
        framed.hold(false);
        assert_eq!(framed.dev.events, spi);

        // With its supply down it is off, whatever the pin reads.
        let mut off = Pins::new(true);
        off.off = true;
        off.address(0x15);
        off.clocks([true; 20].into_iter());
        assert_eq!(off.dev.events, []);
    }

    #[test]
    fn a_held_target_hears_its_address_in_a_record() {
        let mut pins = Pins::new(true);
        let at = Time::from_ps(9_000_000);
        for address in [0x16, 0x15] {
            let ops = [I2cOp::Start, I2cOp::Write(address << 1)];
            assert_eq!(pins.engine.take_ops(at, &ops, &mut pins.dev), None);
        }
        assert_eq!(pins.dev.events, [Ev::Held(Talk::Address)]);
    }

    /// A target that loses its supply in a transfer of records forgets it, also when the supply is
    /// back before the next record.
    #[test]
    fn a_power_cycle_ends_a_transfer_of_records() {
        let mut pins = Pins::new(false);
        let at = Time::from_ps(1);
        let read = [I2cOp::Start, I2cOp::Write(0x15 << 1 | 1)];
        assert_eq!(pins.engine.take_ops(at, &read, &mut pins.dev), Some(0));
        for off in [true, false] {
            pins.off = off;
            pins.set(true, true);
        }
        let more = [I2cOp::MasterAck(true), I2cOp::Read];
        assert_eq!(pins.engine.take_ops(at, &more, &mut pins.dev), None);
        assert_eq!(pins.dev.events, [Ev::StartRead]);
    }

    /// A transfer of records that goes on on the pins reaches the target as one transfer, from any
    /// clock of its address, of a byte it writes and of one it reads.
    #[test]
    fn a_transfer_of_records_goes_on_on_the_pins() {
        use I2cOp::{Read, Start, Write};
        let bits = |byte: u8| (0..8).rev().map(move |shift| byte >> shift & 1 == 1);
        let at = Time::from_ps(1);
        let (own, own_read) = (0x15 << 1, 0x15 << 1 | 1);
        let leaves = |before: &[I2cOp], byte: u8, clocks: u8| {
            let mut pins = Pins::new(false);
            let (bits, whole) = match clocks {
                ..8 => (byte >> (8 - clocks), None),
                _ => (byte, Some(Write(byte))),
            };
            let leave = I2cOp::ToPins { clocks, bits };
            let ops: Vec<_> = (before.iter().copied().chain(whole).chain([leave])).collect();
            pins.engine.take_ops(at, &ops, &mut pins.dev);
            pins
        };
        let whole = [Ev::StartWrite, Ev::Write(0xa5), Ev::Write(0x3c), Ev::Stop];
        for clocks in 1..=9 {
            let rest = |byte: u8| bits(byte).chain([true]).skip(clocks.into());
            for (before, byte, after) in [
                (&[Start][..], own, &[0xa5, 0x3c][..]),
                (&[Start, Write(own)], 0xa5, &[0x3c]),
            ] {
                let mut pins = leaves(before, byte, clocks);
                pins.clocks(rest(byte));
                for &byte in after {
                    pins.clocks(bits(byte).chain([true]));
                }
                pins.set(false, false);
                pins.set(true, false);
                pins.set(true, true);
                assert_eq!(pins.dev.events, whole, "{clocks} clocks into {byte:02x}");
            }

            let mut pins = leaves(&[Start], own_read, clocks);
            pins.clocks(rest(own_read));
            pins.set(false, true);
            assert_eq!(pins.dev.events, [Ev::StartRead, Ev::Read(0)], "{clocks}");
        }

        for clocks in 1..=8 {
            let mut pins = Pins::new(false);
            pins.dev.pointer = 0xa7;
            let leave = I2cOp::ToPins { clocks, bits: 0 };
            let ops = [Start, Write(own_read), Read, leave];
            pins.engine.take_ops(at, &ops, &mut pins.dev);
            let mut sent = Vec::new();
            for _ in clocks..8 {
                pins.set(false, true);
                sent.push(!pins.engine.due.is_some_and(Pending::low));
                pins.set(true, true);
            }
            assert!(bits(0xb4).skip(clocks.into()).eq(sent), "{clocks}");
            pins.clocks([true].into_iter());
            let whole = [Ev::StartRead, Ev::Read(0xb4), Ev::MasterAck(false)];
            assert_eq!(pins.dev.events, whole, "{clocks}");
        }
    }

    /// A transfer of records cut off inside a byte this target sends leaves it holding SDA low on
    /// its pad, 1 ps later. It holds on through a START, which is no fall of SDA, until the clocks it
    /// has not had yet and a bit it sends as 1. One that sends a 1 there holds nothing.
    #[test]
    fn a_transfer_of_records_cut_off_in_a_read_byte_leaves_sda_held() {
        let at = Time::from_ps(9_000_000);
        for (byte, clocks, held) in [(0x01, 3, true), (0x01, 0, true), (0xFF, 3, false)] {
            let mut pins = Pins::new(false);
            (pins.t, pins.dev.mem[0]) = (at.as_ps(), byte);
            let cut = I2cOp::Cut {
                clocks,
                bits: 0,
                sda: true,
                low: held,
                fell: Some(Time::from_ps(8_000_000)),
                reset: true,
            };
            let ops = [I2cOp::Start, I2cOp::Write(0x15 << 1 | 1), I2cOp::Read, cut];
            pins.engine.take_ops(at, &ops, &mut pins.dev);
            assert!(!pins.engine.sda_low, "no pad moves at the cut");
            let next = Time::from_ps(at.as_ps() + 1);
            assert_eq!(pins.engine.take_due(next), held.then_some(true));
            if !held {
                continue;
            }
            // The cut let SCL go, which was one clock.
            let left = 8 - clocks - 1;
            for k in 0..left {
                pins.set(false, false);
                let due = pins.engine.due_at();
                let low = due.map_or(Some(true), |at| pins.engine.take_due(at));
                assert_eq!(low, Some(k + 1 != left), "{clocks} clocks, {k} more");
                pins.set(true, k + 1 == left);
            }
        }
    }

    /// A START is the SDA fall in SCL's high side, also a repeated one, and no fall of a bit.
    #[test]
    fn a_start_is_told_from_the_bits_around_it() {
        let edges = |falls: &[(u64, bool, bool)]| {
            let edge = |&(ps, scl, high)| I2cEdge {
                at: Time::from_ps(ps),
                scl,
                high,
            };
            started(&falls.iter().map(edge).collect::<Vec<_>>())
        };
        let (scl, sda) = (true, false);
        let bits = [(3, scl, false), (4, sda, true), (5, scl, true)];
        let more = [(6, scl, false), (7, sda, false), (8, scl, true)];
        let first = [&[(1, sda, false)], &bits[..], &more[..]].concat();
        assert_eq!(edges(&first), Some(Time::from_ps(1)));
        let again = [
            &more[..],
            &[(9, scl, false), (10, sda, true), (11, scl, true)],
        ]
        .concat();
        assert_eq!(edges(&again), None);
        let again = [&again[..], &[(12, sda, false), (13, scl, false)]].concat();
        assert_eq!(edges(&again), Some(Time::from_ps(12)));
    }

    /// A target whose supply comes up inside a transfer of records answers from the next START on.
    #[test]
    fn a_target_that_comes_up_after_a_start_has_not_heard_it() {
        let mut pins = Pins::new(false);
        pins.off = true;
        pins.set(true, true);
        pins.off = false;
        pins.set(true, true);
        let up = pins.t;
        let start = |ps: u64| I2cSent {
            ops: vec![I2cOp::Start, I2cOp::Write(0x15 << 1)],
            edges: [(ps, false), (ps + 1, true)]
                .map(|(ps, scl)| I2cEdge {
                    at: Time::from_ps(ps),
                    scl,
                    high: false,
                })
                .to_vec(),
        };
        assert!(pins.engine.missed(&start(up - 1)));
        assert!(!pins.engine.missed(&start(up + 1)));
        assert_eq!(pins.engine.up, None);
        let mut on = Pins::new(false);
        assert!(!on.engine.missed(&start(on.t - 1)));
    }

    struct Step {
        engine: Engine,
        t: u64,
        scl: bool,
        master: bool,
        driven: bool,
    }

    impl Step {
        fn power(dev: &mut Dev) -> Step {
            let mut step = Step {
                engine: Engine::new(Bus {
                    address: 0x15,
                    scl: 0,
                    sda: 1,
                    reset: None,
                    address_high: None,
                    power: &[],
                }),
                t: 0,
                scl: true,
                master: true,
                driven: false,
            };
            step.go(dev, true, true);
            step
        }

        fn wire(&self) -> bool {
            self.master && !self.driven
        }

        fn go(&mut self, dev: &mut Dev, scl: bool, master: bool) {
            self.t += 1_000;
            self.scl = scl;
            self.master = master;
            self.engine
                .edge(Time::from_ps(self.t), scl, self.wire(), false, dev);
            self.pump(dev);
        }

        fn pump(&mut self, dev: &mut Dev) {
            let limit = self.t + DATA_HOLD_PS + 2;
            while let Some(due) = self.engine.due_at() {
                if due.as_ps() > limit {
                    break;
                }
                match self.engine.take_due(due) {
                    Some(low) => {
                        self.driven = low;
                        self.t = due.as_ps();
                        self.engine.edge(due, self.scl, self.wire(), false, dev);
                    }
                    None => break,
                }
            }
        }

        fn start(&mut self, dev: &mut Dev) {
            self.go(dev, true, true);
            self.go(dev, true, false);
        }

        fn bit(&mut self, dev: &mut Dev, high: bool) {
            self.go(dev, false, high);
            self.go(dev, true, high);
        }

        fn byte(&mut self, dev: &mut Dev, byte: u8) {
            for shift in (0..8).rev() {
                self.bit(dev, (byte >> shift) & 1 == 1);
            }
        }

        fn ack_clock(&mut self, dev: &mut Dev) {
            self.go(dev, false, true);
            self.go(dev, true, true);
        }

        fn read_byte(&mut self, dev: &mut Dev) {
            for _ in 0..8 {
                self.go(dev, false, true);
                self.go(dev, true, true);
            }
        }

        fn master_ack(&mut self, dev: &mut Dev, ack: bool) {
            self.go(dev, false, !ack);
            self.go(dev, true, !ack);
        }

        fn ack_rise_while_still_driving(&mut self, dev: &mut Dev) {
            self.t += 1_000;
            self.scl = false;
            self.master = true;
            self.engine
                .edge(Time::from_ps(self.t), false, self.wire(), false, dev);
            self.t += 1_000;
            self.scl = true;
            self.engine
                .edge(Time::from_ps(self.t), true, self.wire(), false, dev);
        }

        fn stop(&mut self, dev: &mut Dev) {
            self.go(dev, false, false);
            self.go(dev, true, false);
            self.go(dev, true, true);
        }

        fn repeated_start(&mut self, dev: &mut Dev) {
            self.go(dev, false, true);
            self.go(dev, true, true);
            self.go(dev, true, false);
        }
    }

    #[test]
    fn another_address_starts_no_transfer() {
        let mut dev = Dev::new();
        let mut step = Step::power(&mut dev);
        step.start(&mut dev);
        step.byte(&mut dev, 0x16 << 1);
        step.ack_clock(&mut dev);
        step.stop(&mut dev);
        assert_eq!(dev.events, vec![Ev::Stop]);
    }

    #[test]
    fn a_refused_byte_is_nacked_and_a_master_ack_precedes_the_next_read() {
        let mut dev = Dev::new();
        dev.nack = Some(0x11);
        let mut step = Step::power(&mut dev);
        step.start(&mut dev);
        step.byte(&mut dev, 0x15 << 1);
        step.ack_clock(&mut dev);
        assert!(step.driven, "the address is ACKed");
        step.byte(&mut dev, 0x10);
        step.ack_clock(&mut dev);
        assert!(step.driven, "0x10 is ACKed");
        step.byte(&mut dev, 0x5A);
        step.ack_clock(&mut dev);
        assert!(step.driven, "0x5A is ACKed");
        step.byte(&mut dev, 0x5B);
        step.ack_clock(&mut dev);
        assert!(!step.driven, "0x5B, at the refused pointer, is NACKed");
        step.stop(&mut dev);
        step.start(&mut dev);
        step.byte(&mut dev, 0x15 << 1);
        step.ack_clock(&mut dev);
        step.byte(&mut dev, 0xA7);
        step.ack_clock(&mut dev);
        assert!(step.driven, "0xA7 is ACKed");
        step.repeated_start(&mut dev);
        step.byte(&mut dev, (0x15 << 1) | 1);
        step.ack_clock(&mut dev);
        assert!(step.driven, "the read address is ACKed");
        step.read_byte(&mut dev);
        step.master_ack(&mut dev, true);
        step.read_byte(&mut dev);
        step.master_ack(&mut dev, false);
        step.stop(&mut dev);
        assert_eq!(
            dev.events,
            vec![
                Ev::StartWrite,
                Ev::Write(0x10),
                Ev::Write(0x5A),
                Ev::Write(0x5B),
                Ev::Stop,
                Ev::StartWrite,
                Ev::Write(0xA7),
                Ev::StartRead,
                Ev::Read(0xB4),
                Ev::MasterAck(true),
                Ev::Read(0),
                Ev::MasterAck(false),
                Ev::Stop,
            ]
        );
    }

    /// Bit 0 of 0xB4 is 0, so the target still drives SDA when the ACK rise comes inside the
    /// hold. The events stop at that read. After the next fall the target is not driving, and
    /// no read ACK or further byte appears.
    #[test]
    fn a_read_ack_while_the_target_still_drives_goes_idle() {
        let mut dev = Dev::new();
        dev.mem[0] = 0xB4;
        let mut step = Step::power(&mut dev);
        step.start(&mut dev);
        step.byte(&mut dev, (0x15 << 1) | 1);
        step.ack_clock(&mut dev);
        step.read_byte(&mut dev);
        assert!(step.driven, "bit 0 of 0xB4 holds SDA");
        step.ack_rise_while_still_driving(&mut dev);
        let held = vec![Ev::StartRead, Ev::Read(0xB4)];
        assert_eq!(dev.events, held);
        step.t += 1_000;
        step.scl = false;
        step.engine
            .edge(Time::from_ps(step.t), false, step.wire(), false, &mut dev);
        step.pump(&mut dev);
        assert!(!step.driven, "the target is not driving after the fall");
        assert_eq!(dev.events, held, "no read ack and no further byte");
    }

    #[test]
    fn answered_tracks_address_ack_on_both_edges_and_records() {
        let mut dev = Dev::new();
        let mut step = Step::power(&mut dev);
        assert!(!step.engine.answered);
        step.start(&mut dev);
        step.byte(&mut dev, 0x16 << 1);
        step.ack_clock(&mut dev);
        step.stop(&mut dev);
        assert!(!step.engine.answered, "other address does not count");
        step.start(&mut dev);
        step.byte(&mut dev, 0x15 << 1);
        step.ack_clock(&mut dev);
        step.stop(&mut dev);
        assert!(step.engine.answered, "edge ACK marks target answered");

        let mut rec_dev = Dev::new();
        let mut rec = Engine::new(Bus {
            address: 0x15,
            scl: 0,
            sda: 1,
            reset: None,
            address_high: None,
            power: &[],
        });
        assert!(!rec.answered);
        let ops = [I2cOp::Start, I2cOp::Write(0x16 << 1), I2cOp::Stop];
        assert_eq!(rec.take_ops(Time::from_ps(1), &ops, &mut rec_dev), None);
        assert!(!rec.answered);
        let ops = [I2cOp::Start, I2cOp::Write(0x15 << 1), I2cOp::Stop];
        assert_eq!(rec.take_ops(Time::from_ps(2), &ops, &mut rec_dev), Some(0));
        assert!(rec.answered, "record ACK marks target answered");
    }
}
