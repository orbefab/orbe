use orbe_model::{Duty, Pulses, Spi, Time};

/// A record a chip sent, and which of its outputs it went out on. An output is an index in the
/// chip's drives. The engine names each output's net, so a receiver on that net takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sent {
    pub start: Time,
    pub end: Time,
    /// The peripheral that sent the record, such as `RMT`, `SPI2` or `LEDC`.
    pub peripheral: &'static str,
    /// The chip's pin that names the link.
    pub pin: &'static str,
    pub kind: SentKind,
}

/// A `Duty` whose `duty` is `None` says the pin stopped carrying the PWM and is a plain level
/// again.
#[derive(Clone, Debug, PartialEq)]
pub enum SentKind {
    /// `bang` says what the record holds of its clock's edges when firmware shifted its bits out
    /// by toggling port pins, and is `None` for an SPI peripheral's record.
    Spi {
        spi: Spi,
        pins: SpiPins,
        bang: Option<BangClock>,
    },
    Pulses {
        pulses: Pulses,
        output: usize,
    },
    Duty {
        duty: Option<Duty>,
        output: usize,
    },
    /// An I2C master's bus events on its SCL and SDA outputs, up to the point where its targets
    /// act on the last one.
    I2c {
        i2c: I2cSent,
        scl: usize,
        sda: usize,
    },
}

/// What a record of bits that firmware shifted out by toggling a clock and a data pin says of
/// the clock's edges, which no pad made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BangClock {
    /// The shortest time between two moves of the clock in the record, so the engine can judge
    /// the bus's lines against it as it judges a bus on its edges. `None` when it moved once.
    pub gap: Option<Time>,
    /// The chip shows the host its clock rising from the record's end, a rise whose bit the
    /// record already holds, so a target that takes the record shifts nothing at that rise.
    pub shown_rise: bool,
}

/// What an I2C master put on the bus in one record, as byte-level events. The record ends at
/// the instant a pin-level target would act on its last event. `edges` are the level changes a
/// pin-level bus would have put on SCL and SDA since the record before, in time order, which no
/// pad makes, so the engine can judge the lines' edges as it judges a bus on its edges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct I2cSent {
    pub ops: Vec<I2cOp>,
    pub edges: Vec<I2cEdge>,
}

/// A level change of a bus line that runs as records: SCL or SDA, as this master and the
/// targets' answers would pull it, at the time a pin-level bus would move it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct I2cEdge {
    pub at: Time,
    /// SCL, rather than SDA.
    pub scl: bool,
    /// The line rose, rather than fell.
    pub high: bool,
}

impl I2cSent {
    /// Whether the master reads an answer at the record's end, the ACK of a byte it wrote or a
    /// byte it reads. The answer is one byte, whose bits read 1 where no target drives SDA low.
    pub fn reads(&self) -> bool {
        matches!(self.ops.last(), Some(I2cOp::Write(_) | I2cOp::Read))
    }
}

/// One I2C bus event, as a pin-level target sees it. `Start` is a START or a repeated START, and
/// it ends at the next event. `Write` ends at the byte's eighth SCL rise, where a target takes
/// the byte, and its answer is the ACK in bit 0, low for an ACK. `Read` ends at the SCL fall
/// that starts a byte the master reads, where a target puts its first bit on SDA, and its answer
/// is the byte. `MasterAck` ends at the SCL rise of the master's ACK after a byte it read, `true`
/// for an ACK that asks for another byte. `Stop` ends at SDA's rise. `ToPins` ends at an SCL fall,
/// from which the master goes on on its pins. The byte under way has had `clocks` clocks, 9 with its
/// ACK, and the first 8 carried `bits`. `Cut` ends where the master lets both lines go inside a
/// transfer, as a reset does, and the bus goes on on its pins too. The master held `sda` until
/// then, the targets held SDA low if `low`, and SCL had been low since `fell`, or was high. `reset`
/// says a reset or a lost supply did it, and not the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum I2cOp {
    Start,
    Write(u8),
    Read,
    MasterAck(bool),
    Stop,
    ToPins {
        clocks: u8,
        bits: u8,
    },
    Cut {
        clocks: u8,
        bits: u8,
        sda: bool,
        low: bool,
        fell: Option<Time>,
        reset: bool,
    },
}

/// What an I2C bus that runs as records holds each transfer to, and when a target's SDA change
/// lands. A pin-level target moves SDA [`I2cHold::target_hold_ps`] after each SCL fall, so a
/// transfer whose SCL low is not longer than that breaks the target's hold on its edges, which
/// records do not show. Such a transfer has no model on a bus whose mode is fixed for the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct I2cHold {
    /// Picoseconds, the shortest SCL low a transfer may have.
    pub min_low_ps: u64,
    /// Picoseconds after an SCL fall that a target's SDA change lands, as a pin-level target
    /// drives it.
    pub target_hold_ps: u64,
}

impl I2cHold {
    /// Whether a transfer whose SCL low is `low_ps` runs as records.
    pub fn allows(&self, low_ps: u64) -> bool {
        low_ps >= self.min_low_ps
    }
}

/// The outputs of an SPI host's CS, SCLK and data pins. `None` for a signal on a pad that is
/// none of the chip's outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpiPins {
    pub cs: Option<usize>,
    pub sclk: Option<usize>,
    /// D0 to D3.
    pub data: [Option<usize>; 4],
}

/// The watches the host adds after the chip's own for one I2C bus it armed, by their index.
#[derive(Clone, Debug, Default)]
pub struct I2cWatches {
    /// High while something feeds the regulator that feeds the bus's pull-ups, when one does.
    pub fed: Option<usize>,
    pub targets: Vec<I2cTargetWatches>,
}

/// The watches of one target on an armed bus.
#[derive(Clone, Debug)]
pub struct I2cTargetWatches {
    /// Its address, and the watch of the pin that picks another while high, with that one.
    pub address: u8,
    pub address_high: Option<(usize, u8)>,
    /// Its supplies, all high while it is on.
    pub power: Vec<usize>,
}

impl I2cWatches {
    /// The addresses nothing answers any more as the watches' levels go from `before` to `now`.
    pub fn lost(&self, before: &[bool], now: &[bool]) -> Vec<u8> {
        let answered = |address| self.targets.iter().any(|t| t.answers(now) == Some(address));
        let had = self.targets.iter().filter_map(|t| t.answers(before));
        had.filter(|&address| !answered(address)).collect()
    }
}

impl I2cTargetWatches {
    /// The address it answers on `levels`, while it is on.
    fn answers(&self, levels: &[bool]) -> Option<u8> {
        let on = self.power.iter().all(|&watch| levels[watch]);
        on.then(|| match self.address_high {
            Some((watch, address)) if levels[watch] => address,
            _ => self.address,
        })
    }
}
