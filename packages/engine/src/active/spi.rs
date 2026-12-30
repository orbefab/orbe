//! The host's SPI target engine. It takes each `Spi` record routed to its target, drops one while
//! the target is in reset or when a lane it used sits on another net than the target's data pin,
//! and for the rest asks [`SpiTarget::answer`] for each byte the record reads, then calls
//! [`SpiTarget::transaction`]. A target with no MISO takes a record that reads as one that does
//! not, and the host reads what MISO holds.
//!
//! A target with [`Clocked`] pins also reads a line that keeps its edges: a bit at each rise of
//! SCLK with CS low, in modes 0 and 3, most significant first, and a transaction at each byte's
//! last bit, so the device reads its other pins as they stand then. A release of CS drops the bits
//! of a byte that is not whole. A record moves no edge of the line, so no byte comes twice.
//!
//! One [`Hosted::take`](super::native::Hosted::take) enters per landing. The loop below then calls
//! the device on the concrete type, so a transaction's bytes and pixels never cross a `dyn` call.

use orbe_model::{Cs, Drive, Lanes, Miso, Spi, SpiTarget, Time};

use super::native::{Env, Hosting, Port};
use crate::link::{Answers, LinkRow, RecordKind, SpiNets};
use crate::netlist::NetId;

/// The bits a record carries on its one data lane, in the order a shift register's clocks take
/// them: each phase's, then each byte's, most significant first.
pub(crate) fn wire_bits(spi: &Spi) -> impl Iterator<Item = bool> + '_ {
    let phases = (spi.phases.iter()).flat_map(|phase| {
        (0..phase.bits)
            .rev()
            .map(move |k| phase.value >> k & 1 != 0)
    });
    let bytes = (spi.data.iter()).flat_map(|&byte| (0..8).rev().map(move |k| byte >> k & 1 != 0));
    phases.chain(bytes)
}

/// A target's data pins and its reset watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bus {
    /// The nets of D0 to D3.
    pub(crate) data: [NetId; 4],
    /// The watch of the target's reset pin, active low, when it has one.
    pub(crate) reset: Option<usize>,
    /// Whether the target drives D1 when the host reads, as MISO.
    pub(crate) miso: bool,
    /// The watches it reads its bus's edges by, when it can.
    pub(crate) clocked: Option<Clocked>,
}

/// Which of a target's watches are CS, active low, SCLK, its data and its supply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Clocked {
    pub(crate) cs: usize,
    pub(crate) sclk: usize,
    pub(crate) data: usize,
    pub(crate) power: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Engine {
    bus: Bus,
    /// SCLK reads high.
    sclk: bool,
    /// The bits of the byte its edges bring, and how many.
    shifter: u8,
    bits: u8,
    /// Its edges brought a byte since CS went low.
    open: bool,
    /// The reset pin reads low.
    reset: bool,
    /// The first transaction it dropped for a lane on another net, and its sender.
    miswired: Option<(Time, u16)>,
}

impl Engine {
    pub(crate) const fn new(bus: Bus) -> Engine {
        Engine {
            bus,
            sclk: false,
            shifter: 0,
            bits: 0,
            open: false,
            reset: false,
            miswired: None,
        }
    }

    /// Whether each lane the transaction uses sits on the target's own data pin. A read uses
    /// D1, MISO, on a target that has it.
    fn wired(&self, spi: &Spi, nets: &SpiNets) -> bool {
        let read = if spi.miso == Miso::None || !self.bus.miso {
            1
        } else {
            2
        };
        let used = spi
            .phases
            .iter()
            .map(|phase| phase.lanes.count())
            .chain([spi.lanes.count(), read])
            .max()
            .unwrap_or(1);
        (0..usize::from(used)).all(|k| nets.data[k] == Some(self.bus.data[k]))
    }

    /// Takes the edge of its bus that `levels` bring, if any.
    fn clock<D: SpiTarget>(
        &mut self,
        dev: &mut Hosting<D>,
        env: Env<'_>,
        at: Time,
        levels: &[bool],
        pins: Clocked,
    ) {
        let rose = levels[pins.sclk] && !self.sclk;
        self.sclk = levels[pins.sclk];
        let mut send = |data: &[u8], cs| {
            let spi = Spi {
                phases: Vec::new(),
                lanes: Lanes::One,
                data: data.into(),
                clock_hz: 0,
                cs,
                miso: Miso::None,
            };
            dev.call(env, at, |device, cx| device.transaction(cx, at, &spi));
        };
        if self.reset || !levels[pins.power] {
            (self.bits, self.open) = (0, false);
        } else if levels[pins.cs] {
            self.bits = 0;
            if std::mem::take(&mut self.open) {
                send(&[], Cs::Released);
            }
        } else if rose {
            self.shifter = self.shifter << 1 | u8::from(levels[pins.data]);
            self.bits += 1;
            if self.bits == 8 {
                self.bits = 0;
                self.open = true;
                send(&[self.shifter], Cs::Held);
            }
        }
    }
}

/// It drives no pin: a record carries what MISO reads.
impl<D: SpiTarget> Port<D> for Engine {
    const PINS: usize = 0;

    fn drive(&self, _image: &mut [Drive]) {}

    fn due_at(&self) -> Option<Time> {
        None
    }

    fn take_due(&mut self, _dev: &mut Hosting<D>, _env: Env<'_>, _at: Time) -> bool {
        unreachable!("the SPI engine has nothing due")
    }

    fn input(&mut self, dev: &mut Hosting<D>, env: Env<'_>, at: Time, levels: &[bool]) {
        self.reset = self.bus.reset.is_some_and(|watch| !levels[watch]);
        if let Some(pins) = self.bus.clocked {
            self.clock(dev, env, at, levels, pins);
        }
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
            let RecordKind::Spi { spi, nets, .. } = &row.record.kind else {
                continue;
            };
            self.bits = 0;
            if self.reset {
                continue;
            }
            if !self.wired(spi, nets) {
                self.miswired.get_or_insert((at, row.sender));
                continue;
            }
            let before = match spi.miso {
                Miso::Duplex => 0,
                Miso::None | Miso::Read(_) => spi.data.len(),
            };
            for read in 0..spi.reads() {
                let index = before + read;
                let data = &spi.data[..index.min(spi.data.len())];
                let byte = dev.call(env, at, |device, cx| {
                    device.answer(cx, at, &spi.phases, data, index)
                });
                if let Some(byte) = byte {
                    answers.drive(row, read, byte);
                }
            }
            dev.call(env, at, |device, cx| device.transaction(cx, at, spi));
        }
    }

    fn miswired(&self) -> Option<(Time, u16)> {
        self.miswired
    }
}
