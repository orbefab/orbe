//! Whether a rail holds still, or moves only in steps, for the whole run.
//!
//! An I2C bus that runs as records loads its rails by the share of the time its lines are low,
//! not low by low. A few hundred microvolts lie between the two. On a rail that holds still or
//! steps, that moves nothing. On one that slopes past a pin's limit, or a regulator at the edge of
//! its range, it moves when the limit is passed by microseconds. So [`Rails::steady`] takes only
//! what it can tell from the netlist, and any part it doesn't know makes a rail unsteady.
//!
//! - One steady source feeds the rail: a grounded voltage source, or a diode or a linear
//!   regulator from a rail that is steady itself. The load stays under half of what any current
//!   limit on the way gives, and a regulator's input clears its dropout.
//! - Nothing that takes time to charge shares the rail with something that switches. A capacitor
//!   right on the rail needs a regulator or an ideal source there, since a diode or a fuse lets
//!   the rail slope with it.

use crate::active::Chip;
use crate::active::route::NetLines;
use crate::netlist::{Chip as ChipModel, Model, NetId, Netlist, PartId};
use crate::passive::{Capacitor, VoltageSource};

/// The share of a current limit the load may reach.
const LIMIT_SHARE: f64 = 0.5;

/// Volt, how far a regulator's input stays above where it drops out.
const DROPOUT_MARGIN: f64 = 0.1;

/// Ohm, the most in series with a source that feeds a rail, such as a 9 V battery's 1.7 ohm, and
/// the least in series with one that only signals.
const SOURCE_OHMS: f64 = 10.0;
const SIGNAL_OHMS: f64 = 100.0;

/// Farad, a load a chip's pin charges in a few nanoseconds, such as a crystal's 22 pF.
const SMALL_FARADS: f64 = 100e-12;

/// Ampere, the most all of a chip's pins give together, an ATmega328P's rating on `VCC`.
const PINS_AMPS: f64 = 0.2;

/// Ampere, a load too small to look behind the resistor that takes it.
const SMALL_AMPS: f64 = 1e-3;

/// The most nets a walk goes from a rail.
const DEPTH: usize = 8;

/// The rails around `bus`, the lines of a master's I2C bus.
pub(super) struct Rails<'a> {
    pub(super) netlist: &'a Netlist,
    pub(super) lines: &'a NetLines,
    pub(super) actives: &'a [Chip],
    pub(super) bus: [NetId; 2],
    /// The master's reset line. Its capacitor charges while the master waits to start.
    pub(super) reset: Option<NetId>,
}

impl Rails<'_> {
    /// Whether `rail` and what feeds it hold still or move only in steps.
    pub(super) fn steady(&self, rail: NetId) -> bool {
        self.feed(rail, 0).is_some()
    }

    fn on(&self, net: NetId) -> impl Iterator<Item = (PartId, &Model)> {
        (self.netlist.parts())
            .filter(move |(_, part)| part.model.pins().contains(&net))
            .map(|(id, part)| (id, &part.model))
    }

    /// Volt, the least `rail` sits at under its load, when it is steady.
    fn feed(&self, rail: NetId, depth: usize) -> Option<f64> {
        if depth > DEPTH || rail == NetId::GROUND {
            return None;
        }
        let mut feeds = Vec::new();
        // Whether what feeds the rail keeps a capacitor on it from sloping.
        let mut stiff = false;
        for (id, model) in self.on(rail) {
            match model {
                Model::VoltageSource(source) if source.pins == [rail, NetId::GROUND] => {
                    let ohms = series(source);
                    if !steps_never(source) || ohms > SOURCE_OHMS {
                        return None;
                    }
                    let volts = source.voltage.as_steps()?.initial().si.get();
                    let amps = self.load(rail, volts, None, &mut Vec::new());
                    if over_limit(source, amps) {
                        return None;
                    }
                    stiff = ohms == 0.0;
                    feeds.push(volts - ohms * amps);
                }
                Model::LinearRegulator(reg) if reg.pins[1] == rail => {
                    let input = reg.pins[0];
                    if self.dead(input, id) {
                        continue;
                    }
                    let volts = reg.output_voltage.si.get();
                    let amps = self.load(rail, volts, None, &mut Vec::new());
                    let least = volts
                        + reg.dropout_voltage.si.get()
                        + reg.dropout_resistance.si.get() * amps
                        + DROPOUT_MARGIN;
                    if reg.pins[2] != NetId::GROUND
                        || amps > LIMIT_SHARE * reg.current_limit.si.get()
                        || self.feed(input, depth + 1)? < least
                    {
                        return None;
                    }
                    stiff = true;
                    feeds.push(volts - reg.output_resistance.si.get() * amps);
                }
                _ => {}
            }
        }
        // A fuse and a switch from a source, as on an Uno, carry far more than what a clamp diode
        // on the rail does.
        if feeds.is_empty()
            && let Some(volts) = self.lines.fed_volts(rail)
        {
            let amps = self.load(rail, volts, None, &mut Vec::new());
            let limited = self.netlist.parts().any(|(_, part)| match &part.model {
                Model::VoltageSource(source) if source.pins[1] == NetId::GROUND => {
                    let from = self.load(source.pins[0], volts, None, &mut Vec::new());
                    self.lines.fed_volts(source.pins[0]).is_some() && over_limit(source, from)
                }
                _ => false,
            });
            if limited {
                return None;
            }
            feeds.push(volts - amps);
        }
        if feeds.is_empty() {
            for (id, model) in self.on(rail) {
                let Model::Diode(diode) = model else { continue };
                let [anode, cathode] = diode.pins;
                if cathode != rail || self.dead(anode, id) {
                    continue;
                }
                let volts = self.feed(anode, depth + 1)?;
                let amps = self.load(rail, volts, None, &mut Vec::new());
                feeds.push(volts - diode.drop_at(amps));
            }
        }
        let [volts] = feeds[..] else { return None };
        self.quiet(rail, stiff, depth).then_some(volts)
    }

    /// Whether nothing feeds `net` past part `from`: only capacitors and resistors to ground are
    /// on it, as on the `VIN` of a board that runs from its USB socket.
    fn dead(&self, net: NetId, from: PartId) -> bool {
        self.on(net).all(|(id, model)| match model {
            _ if id == from => true,
            Model::Capacitor(_) => true,
            Model::Resistor(r) => r.pins.contains(&NetId::GROUND),
            _ => false,
        })
    }

    /// Ampere, the most that flows out of `net` at `volts`, not counting what `path` came
    /// through. Infinite when what is on it doesn't tell, such as a chip other than `driver` that
    /// may pull it low.
    fn load(&self, net: NetId, volts: f64, driver: Option<PartId>, path: &mut Vec<NetId>) -> f64 {
        if path.contains(&net) {
            return 0.0;
        }
        if net == NetId::GROUND || path.len() > DEPTH {
            return f64::INFINITY;
        }
        let pulls = |chip: &Chip| {
            chip.part != driver && chip.outputs.iter().any(|output| output.pin == net)
        };
        if self.actives.iter().any(pulls) {
            return f64::INFINITY;
        }
        path.push(net);
        let mut through = |ohms: f64, to: NetId, driver: Option<PartId>| {
            let most = volts / ohms;
            if most < SMALL_AMPS {
                most
            } else {
                most.min(self.load(to, volts, driver, path))
            }
        };
        let mut amps = 0.0;
        for (id, model) in self.on(net) {
            let other = |pins: [NetId; 2]| if pins[0] == net { pins[1] } else { pins[0] };
            amps += match model {
                Model::Capacitor(_) => 0.0,
                Model::Resistor(r) => match r.resistance.fixed() {
                    Some(ohms) => through(ohms.si.get(), other(r.pins), None),
                    None => f64::INFINITY,
                },
                Model::Switch(switch) => {
                    through(switch.on_resistance.si.get(), other(switch.pins), None)
                }
                Model::Diode(d) | Model::Led(d) if d.pins[0] == net => {
                    through(d.series_resistance.si.get(), d.pins[1], None)
                }
                Model::Diode(_) | Model::Led(_) => 0.0,
                Model::LinearRegulator(reg) if reg.pins[0] == net => {
                    let out = through(reg.dropout_resistance.si.get(), reg.pins[1], None)
                        .min(reg.current_limit.si.get());
                    out * (1.0 + reg.ground_current_ratio.si.get()) + reg.quiescent_current.si.get()
                }
                Model::LinearRegulator(reg) if reg.pins[1] == net => 0.0,
                Model::VoltageSource(source) if source.pins == [net, NetId::GROUND] => 0.0,
                Model::VoltageSource(source) if series(source) >= SIGNAL_OHMS => {
                    volts / series(source)
                }
                Model::Chip(_) => {
                    let Some(chip) = self.actives.iter().find(|chip| chip.part == Some(id)) else {
                        path.pop();
                        return f64::INFINITY;
                    };
                    let own = (chip.supply.iter().filter(|supply| supply.vcc == net))
                        .flat_map(|supply| supply.conductances.iter())
                        .fold(0.0, |most: f64, siemens| most.max(volts * siemens));
                    // The bus's pins only pull low, but for the master's weak pull-ups, and its reset
                    // pin only up through its own.
                    let pins: f64 = (chip.outputs.iter())
                        .filter(|output| output.vcc == net && !self.bus.contains(&output.pin))
                        .filter(|output| Some(output.pin) != self.reset)
                        .map(|output| through(output.high.resistance, output.pin, Some(id)))
                        .sum();
                    own + pins.min(PINS_AMPS)
                }
                _ => f64::INFINITY,
            };
        }
        path.pop();
        amps
    }

    /// Whether what is on `rail` draws from it in steps or not at all.
    fn quiet(&self, rail: NetId, stiff: bool, depth: usize) -> bool {
        let mut seen = Seen::default();
        for (id, model) in self.on(rail) {
            let ok = match model {
                Model::Capacitor(c) => {
                    let grounded = c.pins.contains(&NetId::GROUND);
                    seen.stores = true;
                    grounded && stiff && c.initial.is_none()
                }
                Model::LinearRegulator(reg) if reg.pins[1] == rail => true,
                // What it feeds steps too, or its capacitor would slope this rail.
                Model::LinearRegulator(reg) if reg.pins[0] == rail => {
                    depth < DEPTH && self.quiet(reg.pins[1], true, depth + 1)
                }
                Model::Chip(_) => self.draws_in_steps(id, rail, &mut seen),
                Model::VoltageSource(source) if source.pins == [rail, NetId::GROUND] => true,
                // What feeds the rail through a diode is judged as its feed.
                Model::Diode(diode) if diode.pins[1] == rail => {
                    self.lines.fed_volts(rail).is_none() || self.branch(diode.pins[0], rail, false)
                }
                model => match self.link(model, rail) {
                    Some((to, switches)) => {
                        seen.switches |= switches;
                        self.branch(to, rail, switches)
                    }
                    None => false,
                },
            };
            if !ok {
                return false;
            }
        }
        !(seen.stores && seen.switches)
    }

    /// Whether chip `id` draws from `rail` in steps, and so do the loads on its pins.
    fn draws_in_steps(&self, id: PartId, rail: NetId, seen: &mut Seen) -> bool {
        let Some(chip) = self.actives.iter().find(|chip| chip.part == Some(id)) else {
            return false;
        };
        // A servo's motor draws what its speed takes.
        if matches!(self.netlist.part(id).model, Model::Chip(ChipModel::Sg90(_)))
            || chip.supply.as_ref().is_some_and(|supply| supply.ramp > 0)
        {
            return false;
        }
        (chip.outputs.iter())
            .filter(|output| output.vcc == rail && !self.bus.contains(&output.pin))
            .all(|output| {
                seen.switches |= (self.on(output.pin))
                    .any(|(_, model)| !matches!(model, Model::Chip(_) | Model::Capacitor(_)));
                self.branch(output.pin, rail, true)
            })
    }

    /// The other end of a part that carries current straight away, from its end on `net`, and
    /// whether it switches in the run.
    fn link(&self, model: &Model, net: NetId) -> Option<(NetId, bool)> {
        let (pins, switches) = match model {
            Model::Resistor(r) => {
                r.resistance.fixed()?;
                (r.pins, false)
            }
            Model::Switch(switch) => (switch.pins, true),
            Model::Diode(diode) | Model::Led(diode) => (diode.pins, false),
            Model::VoltageSource(source) if series(source) >= SIGNAL_OHMS => {
                (source.pins, !steps_never(source))
            }
            _ => return None,
        };
        Some((if pins[0] == net { pins[1] } else { pins[0] }, switches))
    }

    /// Whether what is behind `from`, up to ground, a rail or the bus, loads `rail` in steps:
    /// it holds only known parts, and none that takes time to charge beside one that switches.
    fn branch(&self, from: NetId, rail: NetId, switches: bool) -> bool {
        let mut seen = Seen {
            stores: false,
            switches,
        };
        let mut nets = vec![from];
        let mut k = 0;
        while let Some(&net) = nets.get(k) {
            k += 1;
            if net == rail
                || net == NetId::GROUND
                || Some(net) == self.reset
                || self.bus.contains(&net)
                || self.lines.fixed(net)
            {
                continue;
            }
            for (id, model) in self.on(net) {
                let next = match model {
                    Model::Capacitor(c) if c.capacitance.si.get() <= SMALL_FARADS => None,
                    Model::Capacitor(Capacitor { pins, initial, .. }) => {
                        if initial.is_some() {
                            return false;
                        }
                        seen.stores = true;
                        Some(if pins[0] == net { pins[1] } else { pins[0] })
                    }
                    Model::Chip(_) => {
                        let Some(chip) = self.actives.iter().find(|c| c.part == Some(id)) else {
                            return false;
                        };
                        let ramps = chip.supply.as_ref().is_some_and(|supply| supply.ramp > 0);
                        if ramps
                            || matches!(model, Model::Chip(ChipModel::Sg90(s)) if s.pins[0] == net)
                        {
                            return false;
                        }
                        seen.switches |= (chip.outputs.iter())
                            .any(|output| output.pin == net || output.vcc == net);
                        None
                    }
                    model => {
                        let Some((to, switches)) = self.link(model, net) else {
                            return false;
                        };
                        seen.switches |= switches;
                        Some(to)
                    }
                };
                nets.extend(next.filter(|next| !nets.contains(next)));
            }
        }
        !(seen.stores && seen.switches)
    }
}

/// What a walk met: a capacitor, and something that switches in the run.
#[derive(Default)]
struct Seen {
    stores: bool,
    switches: bool,
}

/// Ohm, what `source` holds in series.
fn series(source: &VoltageSource) -> f64 {
    (source.series_resistance.as_ref()).map_or(0.0, |ohms| ohms.si.get())
}

fn steps_never(source: &VoltageSource) -> bool {
    (source.voltage.as_steps()).is_some_and(|steps| steps.events().is_empty())
}

fn over_limit(source: &VoltageSource, amps: f64) -> bool {
    (source.current_limit.as_ref()).is_some_and(|limit| amps > LIMIT_SHARE * limit.si.get())
}
