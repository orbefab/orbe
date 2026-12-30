//! What a device model is written against: time, pins, the records chips send each other, the
//! frames radios put on the air, and the `Device` trait with its role traits.
//!
//! Unstable. [docs/engine/model.md](../../../docs/engine/model.md) says what a device
//! implements and what is still to come.

/// The air: its own module, since its [`air::Ack`] is not an I2C [`Ack`].
pub mod air;
mod device;
mod pages;
mod pins;
mod pixel;
mod record;
mod serial;
mod sha256;
mod tearing;
mod time;
mod world;

pub use device::{
    Ack, Cx, Device, Dir, Draw, Drawn, DutyTarget, Error, Event, Fields, GlassCheck, I2cTarget,
    Idle, Inputs, OneWireTarget, Panel, Params, PulseTarget, Settings, Shifted, Shows, Slot,
    SpiTarget, State, Talk, Value, View, WrongStart,
};
pub use pages::HeapPages;
pub use pins::{Drive, Drives, Levels, Stop};
pub use pixel::widen;
pub use record::{Cs, Duty, Lanes, Miso, Pulses, Spi, SpiPhase};
pub use serial::{SerialIn, SerialOut};
pub use sha256::Sha256;
pub use tearing::TearingLine;
pub use time::Time;
pub use world::{Quantity, Readings, Row};
