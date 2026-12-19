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
    /// Prototype: an I2C master's bus events up to one point where the targets act, on its SCL
    /// and SDA outputs.
    I2c {
        i2c: I2cSent,
        scl: usize,
        sda: usize,
    },
}

/// Prototype: what an I2C master put on the bus, as byte-level events, ending at the instant
/// the pin-level targets would act on the last one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct I2cSent {
    pub ops: Vec<I2cOp>,
    /// Picoseconds SCL stays low and high in a bit, for the edge check.
    pub low_ps: u64,
    pub high_ps: u64,
}

impl I2cSent {
    /// Whether the master reads an answer at the record's end: the ACK of a written byte, or a
    /// read byte. One answer byte, all ones where no target drives.
    pub fn reads(&self) -> bool {
        matches!(self.ops.last(), Some(I2cOp::Write(_) | I2cOp::Read))
    }
}

/// One I2C bus event. `Write` ends at the byte's eighth SCL rise, `Read` at the SCL fall that
/// starts the byte, `MasterAck` at the ACK's SCL rise and `Stop` at SDA's rise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum I2cOp {
    Start,
    Write(u8),
    Read,
    MasterAck(bool),
    Stop,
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
