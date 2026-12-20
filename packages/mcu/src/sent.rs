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
    Spi {
        spi: Spi,
        pins: SpiPins,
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

/// What an I2C master put on the bus in one record, as byte-level events. The record ends at
/// the instant a pin-level target would act on its last event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct I2cSent {
    pub ops: Vec<I2cOp>,
}

impl I2cSent {
    /// Whether the master reads an answer at the record's end: the ACK of a byte it wrote, or a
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
/// for an ACK that asks for another byte. `Stop` ends at SDA's rise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum I2cOp {
    Start,
    Write(u8),
    Read,
    MasterAck(bool),
    Stop,
}

/// How fast a master may run an I2C bus that runs as records, as the engine judged the bus's
/// lines when it built the run, and when a target's SDA change lands. A transfer on the bus that
/// runs faster has no model, since the bus's mode is fixed for the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct I2cHold {
    /// Picoseconds, the shortest SCL period of the I2C modes whose rise limit the lines meet.
    pub min_period_ps: u64,
    /// Picoseconds, the shortest time SCL may stay low or high in a bit.
    pub min_level_ps: u64,
    /// Picoseconds, the shortest time SCL may stay low or high in a bit of a transfer faster
    /// than every I2C mode. `None` when the lines do not meet Fast-mode Plus, so no faster
    /// transfer runs.
    pub past_modes_level_ps: Option<u64>,
    /// Picoseconds after an SCL fall that a target's SDA change lands, as a pin-level target
    /// drives it.
    pub target_hold_ps: u64,
}

impl I2cHold {
    /// Whether a transfer whose SCL period is `period_ps`, with `shorter_ps` the shorter of its
    /// low and high, runs as records.
    pub fn allows(&self, period_ps: u64, shorter_ps: u64) -> bool {
        shorter_ps >= self.min_level_ps
            && (period_ps >= self.min_period_ps
                || self
                    .past_modes_level_ps
                    .is_some_and(|level| shorter_ps >= level))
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
