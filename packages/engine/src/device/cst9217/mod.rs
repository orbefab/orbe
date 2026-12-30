//! The `cst9217` touch controller part. Its device sits beside the CST816's, in
//! `cst816/cst9217.rs`: its registers, `INT`, `RST` and its supply. Its pins, its netlist fields
//! and its electrical side are those of the [`cst816`](super::cst816), and this file holds what
//! differs: the bus address, the supply it starts at, the pull-up on `RST`, and a glass that a
//! touch must be on.

#[cfg(test)]
mod tests;

use orbe_model::{Device, Fields};

use super::cst816::model::cst9217 as model;
use super::cst816::{self, Cst816, GND, INT_PIN, RST, SDA, VCC, WireCst816};
use super::{EventSpec, FieldSpec, Row};
use crate::active::i2c::{Bus, Engine};
use crate::active::native::Native;
use crate::active::{Chip, Core, Output};
use crate::netlist::PartId;
use crate::netlist::json::ParseCtx;
use crate::watch::Watch;

/// The bus the I2C engine runs for the part. `RST` low or a lost supply holds it in reset.
const BUS: Bus = Bus {
    address: model::ADDRESS,
    scl: model::WATCH_SCL,
    sda: model::WATCH_SDA,
    reset: Some(model::WATCH_RST),
    address_high: None,
    power: &[model::WATCH_VCC_MIN],
};

/// A finger on the glass: down at `(x, y)`, or up.
const TOUCH: EventSpec = EventSpec {
    fields: &[
        ("x", FieldSpec::Int { max: last(0) }),
        ("y", FieldSpec::Int { max: last(1) }),
        ("down", FieldSpec::Bool),
    ],
    ..cst816::TOUCH
};

/// The last point of the glass along `axis`.
const fn last(axis: usize) -> i64 {
    model::GLASS[axis] as i64 - 1
}

pub(crate) const ROW: Row = Row::new(&[TOUCH]);

/// The pin pairs the chip joins at DC, for `net.floating`: the `cst816`'s, and `RST` to its own
/// pull-up.
pub(crate) const DC_PATHS: [(usize, usize); 3] = [(SDA, GND), (INT_PIN, GND), (RST, VCC)];

pub(crate) fn chip(part: PartId, dev: &Cst816) -> Chip {
    let core = Core::Device(Box::new(Native::new(
        model::Cst9217::new(&Fields::NONE).expect("a cst9217 takes no params"),
        Engine::new(BUS),
        model::OUTPUTS,
    )));
    let [vcc, gnd] = dev.supply();
    let mut chip = cst816::chip_of(part, dev, core);
    // After `SDA` and `INT`, in the order of the device's outputs.
    chip.outputs.push(Output {
        pin: dev.pins[RST],
        pull_up: Some(model::RST_PULL_UP_OHM),
        ..chip.outputs[0].clone()
    });
    let supply = Watch::supply(vcc, gnd, model::VCC_MIN_V, model::VCC_RELEASE_V);
    chip.watches.push(supply);
    chip
}

pub(crate) fn resolve_cst9217(ctx: ParseCtx<'_>, wire: WireCst816) -> Option<Cst816> {
    cst816::resolve(ctx, wire, &TOUCH)
}
