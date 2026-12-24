//! What a part of the chip sent, told whole in place of its edges.
//!
//! The host names the pads whose net goes to parts that take their data whole, and only those.
//! What it hears is what those parts make of the edges: an SPI transfer's bytes, an I2C bus's
//! events, or an RMT send's levels. The edges themselves go no further than the chip, so the run
//! does not stop for them.

use orbe_mcu::I2cOp;
use orbe_model::Time;

use super::spi::Transfer;
use crate::host::tick;
use crate::s3::i2c::OutEdge;
use crate::s3::{Tick, Train};

/// One record of a part that sends whole.
#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Spi(Transfer),
    I2c(Events),
    Pulses(Train),
}

impl Record {
    pub fn end(&self) -> Tick {
        match self {
            Record::Spi(transfer) => transfer.end,
            Record::I2c(events) => events.end,
            Record::Pulses(train) => train.end,
        }
    }
}

impl Events {
    /// Whether the controller waits for an answer to the last.
    pub fn reads(&self) -> bool {
        matches!(self.ops.last(), Some(I2cOp::Write(_) | I2cOp::Read))
    }

    /// Each level change of the lines since the record before: its tick, the pad and the level.
    pub fn lines(&self) -> impl Iterator<Item = (Tick, u8, bool)> + '_ {
        self.edges.iter().map(|edge| {
            let after = tick(Time::from_ps(edge.after_ps));
            let pad = if edge.scl { self.pads.0 } else { self.pads.1 };
            (Tick(edge.at.0 + after.0), pad, edge.high)
        })
    }
}

/// Events of the I2C bus of one controller, up to where its targets act on the last.
#[derive(Clone, Debug, PartialEq)]
pub struct Events {
    /// The controller, 0 or 1.
    pub i2c: usize,
    /// The pads of `SCL` and `SDA`.
    pub pads: (u8, u8),
    pub end: Tick,
    pub ops: Vec<I2cOp>,
    /// The level changes of both lines since the record before.
    pub(crate) edges: Vec<OutEdge>,
}
