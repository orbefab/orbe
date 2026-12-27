//! The diode a chip has from its ground to its supply, part of its protection against static.
//!
//! It holds a supply that something pulls under its ground, such as the charge of a transistor
//! that lets go of a module's rail, near one diode drop. No sheet of a catalog part gives its
//! figures, so the three here are assumed.

use std::collections::BTreeSet;

use crate::chip;
use crate::mna::{Solution, System};
use crate::netlist::{Model, NetId, Netlist};
use crate::semiconductor::junction::{knee, knee_holds};

/// Assumed: the voltage a silicon junction starts to conduct at.
const DROP_V: f64 = 0.6;

/// Assumed: the slope past the drop, the ohm or so of a clamp's metal and silicon, in siemens.
const SLOPE_S: f64 = 1.0;

/// Assumed: the charge the diode takes in one go without harm. A 100 pF body at 100 V holds it,
/// a twentieth of the 2 kV human body model test most sheets state for a pin.
pub(crate) const HARMLESS_C: f64 = 10e-9;

/// One chip's diode, by the nets of its supply and its ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PackageDiode {
    supply: NetId,
    ground: NetId,
}

/// The diodes of `netlist`'s parts, one for each pair of nets.
pub(crate) fn of(netlist: &Netlist) -> Vec<PackageDiode> {
    let diodes: BTreeSet<PackageDiode> = (netlist.parts())
        .flat_map(|(_, part)| on(&part.model))
        .collect();
    diodes.into_iter().collect()
}

/// The diodes one part has. A part whose module has a diode in series with its supply pin has
/// none here, because a reversed supply does not reach its chip.
pub(crate) fn on(model: &Model) -> BTreeSet<PackageDiode> {
    let blocked = matches!(model, Model::Chip(chip) if chip::blocks_reversed_supply(chip));
    let power = (!blocked)
        .then_some(model)
        .and_then(crate::ratings::power_pins);
    (power.into_iter().flat_map(|power| power.supplies))
        .map(|(_, supply, ground)| PackageDiode { supply, ground })
        .collect()
}

/// The amperes the diode carries with its supply `volts` over its ground.
pub(crate) fn amps(volts: f64) -> f64 {
    knee(-volts - DROP_V, SLOPE_S).0
}

impl PackageDiode {
    /// The amperes it carries from its ground to its supply at `x`, linearised at `at`.
    pub(crate) fn current(&self, at: &Solution, x: &Solution) -> f64 {
        let volts = self.volts(at);
        let (amps, slope) = knee(-volts - DROP_V, SLOPE_S);
        amps + slope * (volts - self.volts(x))
    }

    /// What enters its chip at `net` of each ampere it carries.
    pub(crate) fn enters(&self, net: NetId) -> f64 {
        f64::from(u8::from(net == self.ground)) - f64::from(u8::from(net == self.supply))
    }

    /// The volts of its supply over its ground at `x`.
    #[inline]
    fn volts(&self, x: &Solution) -> f64 {
        x.voltage(self.supply) - x.voltage(self.ground)
    }

    /// Whether what it stamped at `before` still holds at `after`.
    #[inline]
    pub(crate) fn settled(&self, before: &Solution, after: &Solution) -> bool {
        let [was, is] = [before, after].map(|x| -self.volts(x) - DROP_V);
        knee_holds(was, is)
    }

    /// Adds it to `system`, linearised at `x`. A supply the right way up costs one comparison.
    #[inline]
    pub(crate) fn stamp(&self, system: &mut System, x: &Solution) {
        let volts = self.volts(x);
        let (amps, slope) = knee(-volts - DROP_V, SLOPE_S);
        if amps > 0.0 {
            system.conductance(self.ground, self.supply, slope);
            system.current(self.ground, self.supply, amps + slope * volts);
        }
    }
}
