//! The diodes a chip has from its ground to its supply and to each signal pin, part of its
//! protection against static.
//!
//! Each holds a pin that something pulls under its ground, such as the charge of a transistor
//! that lets go of a module's rail or a switched emitter follower, near one diode drop. No sheet
//! of a catalog part gives its figures, so the four here are assumed.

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

/// Assumed: how long a dip under the sheet's floor may last without harm, in picoseconds. Above
/// `-DROP_V` the diode carries no charge, so only its length tells a dip from a voltage that
/// stays. A pin or a transistor that lets go of a small board leaves it under for 40 ns at most in
/// orbe's runs, a thousandth of this and less.
pub(crate) const HARMLESS_PS: u64 = 100_000_000;

/// One chip's diode, from its ground net to a supply or signal pin's net.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PackageDiode {
    pin: NetId,
    ground: NetId,
}

/// The diodes of `netlist`'s parts, one for each pair of nets. A pin alone on its net has nothing
/// else to pull it under ground, so its diode is left out.
pub(crate) fn of(netlist: &Netlist) -> Vec<PackageDiode> {
    let mut terminals = vec![0u32; netlist.nets().len()];
    for (_, part) in netlist.parts() {
        for &net in part.model.pins() {
            terminals[net.index()] += 1;
        }
    }
    let diodes: BTreeSet<PackageDiode> = (netlist.parts())
        .flat_map(|(_, part)| on(&part.model))
        .filter(|diode| terminals[diode.pin.index()] > 1)
        .collect();
    diodes.into_iter().collect()
}

/// The diodes one part has: from its ground to each supply pin (unless a series diode blocks
/// reversal) and, for a chip, to each signal pin.
pub(crate) fn on(model: &Model) -> BTreeSet<PackageDiode> {
    let Some(power) = crate::ratings::power_pins(model) else {
        return BTreeSet::new();
    };
    let blocked = matches!(model, Model::Chip(chip) if chip::blocks_reversed_supply(chip));
    let mut diodes = BTreeSet::new();
    if !blocked {
        for &(_, supply, ground) in &power.supplies {
            diodes.insert(PackageDiode {
                pin: supply,
                ground,
            });
        }
    }
    if matches!(model, Model::Chip(_)) {
        let ground = power.ground;
        for (&name, &net) in model.pin_names().iter().zip(model.pins()) {
            if net == ground || matches!(name, "GND" | "VSS" | "GND_8" | "GND_22" | "gnd") {
                continue;
            }
            if power.supplies.iter().any(|&(supply, ..)| supply == name) {
                continue;
            }
            diodes.insert(PackageDiode { pin: net, ground });
        }
    }
    diodes
}

/// The amperes the diode carries with its pin `volts` over its ground.
pub(crate) fn amps(volts: f64) -> f64 {
    knee(-volts - DROP_V, SLOPE_S).0
}

impl PackageDiode {
    /// What enters its chip at `net` of each ampere it carries.
    pub(crate) fn enters(&self, net: NetId) -> f64 {
        f64::from(u8::from(net == self.ground)) - f64::from(u8::from(net == self.pin))
    }

    /// The volts of its pin over its ground at `x`.
    #[inline]
    pub(crate) fn volts(&self, x: &Solution) -> f64 {
        x.voltage(self.pin) - x.voltage(self.ground)
    }

    /// Whether what it stamped at `before` still holds at `after`.
    #[inline]
    pub(crate) fn settled(&self, before: &Solution, after: &Solution) -> bool {
        let was = -self.volts(before) - DROP_V;
        let is = -self.volts(after) - DROP_V;
        (was <= 0.0 && is <= 0.0) || knee_holds(was, is)
    }

    /// Adds it to `system`, linearised at `x`. A pin above `-DROP_V` costs one comparison.
    #[inline]
    pub(crate) fn stamp(&self, system: &mut System, x: &Solution) {
        let volts = self.volts(x);
        let past = -volts - DROP_V;
        if past > 0.0 {
            let (amps, slope) = knee(past, SLOPE_S);
            system.conductance(self.ground, self.pin, slope);
            system.current(self.ground, self.pin, amps + slope * volts);
        }
    }
}
