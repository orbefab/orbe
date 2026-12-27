//! Whether a rail holds still, or moves only in steps, for the whole run.
//!
//! An I2C bus that runs as records loads its rails by the share of the time its lines are low,
//! not low by low. A few hundred microvolts lie between the two. On a rail that holds still or
//! steps, that moves nothing. On one that slopes past a pin's limit, or a regulator at the edge of
//! its range, it moves when the limit is passed by microseconds. So [`Rails::span`] takes only
//! what it can tell from the netlist, and any part it doesn't know makes a rail unsteady.
//!
//! - One steady source feeds the rail: a grounded voltage source, or a diode or a linear
//!   regulator from a rail that is steady itself. The load stays under half of what any current
//!   limit on the way gives, and a regulator's input clears its dropout.
//! - The code can name the most each part on the rail draws. A part it can't, such as NeoPixels or
//!   a display, is no load of 0 A, so its rail isn't steady.
//! - Nothing that takes time to charge shares the rail with something that switches. A capacitor
//!   right on the rail needs a regulator or an ideal source there, since a diode or a fuse lets
//!   the rail slope with it.

use super::i2c_records::rail_volts;
use crate::active::route::NetLines;
use crate::active::{Chip, Output};
use crate::device::bmp280::model::{Bme280Sensor, Bmp280Sensor, Load, Sensor};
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
    /// Volt, the least and the most `rail` sits at, when it and what feeds it hold still or move
    /// only in steps. The least is under all its loads at once, each low of the bus among them,
    /// and the most is under none.
    pub(super) fn span(&self, rail: NetId) -> Option<[f64; 2]> {
        self.feed(rail, 0)
    }

    fn on(&self, net: NetId) -> impl Iterator<Item = (PartId, &Model)> {
        (self.netlist.parts())
            .filter(move |(_, part)| part.model.pins().contains(&net))
            .map(|(id, part)| (id, &part.model))
    }

    /// Ampere, the most what is on `rail` draws from it at `volts`. `None` when a part doesn't tell.
    fn drawn(&self, rail: NetId, volts: f64) -> Option<f64> {
        Some(self.load(rail, volts, None, &mut Vec::new())).filter(|amps| amps.is_finite())
    }

    /// [`Rails::span`] of `rail`, `depth` rails down from the one asked for.
    fn feed(&self, rail: NetId, depth: usize) -> Option<[f64; 2]> {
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
                    let amps = self.drawn(rail, volts)?;
                    if over_limit(source, amps) {
                        return None;
                    }
                    stiff = ohms == 0.0;
                    feeds.push([volts - ohms * amps, volts]);
                }
                Model::LinearRegulator(reg) if reg.pins[1] == rail => {
                    let input = reg.pins[0];
                    if self.dead(input, id) {
                        continue;
                    }
                    let volts = reg.output_voltage.si.get();
                    let amps = self.drawn(rail, volts)?;
                    let least = volts
                        + reg.dropout_voltage.si.get()
                        + reg.dropout_resistance.si.get() * amps
                        + DROPOUT_MARGIN;
                    if reg.pins[2] != NetId::GROUND
                        || amps > LIMIT_SHARE * reg.current_limit.si.get()
                        || self.feed(input, depth + 1)?[0] < least
                    {
                        return None;
                    }
                    stiff = true;
                    feeds.push([volts - reg.output_resistance.si.get() * amps, volts]);
                }
                _ => {}
            }
        }
        // A fuse and a switch from a source, as on an Uno, carry far more than what a clamp diode
        // on the rail does.
        if feeds.is_empty()
            && let Some(volts) = self.lines.fed_volts(rail)
        {
            let amps = self.drawn(rail, volts)?;
            let limited = self.netlist.parts().any(|(_, part)| match &part.model {
                Model::VoltageSource(source) if source.pins[1] == NetId::GROUND => {
                    let from = self.drawn(source.pins[0], volts);
                    self.lines.fed_volts(source.pins[0]).is_some()
                        && from.is_none_or(|amps| over_limit(source, amps))
                }
                _ => false,
            });
            if limited {
                return None;
            }
            feeds.push([volts - amps, volts]);
        }
        if feeds.is_empty() {
            for (id, model) in self.on(rail) {
                let Model::Diode(diode) = model else { continue };
                let [anode, cathode] = diode.pins;
                if cathode != rail || self.dead(anode, id) {
                    continue;
                }
                let [least, volts] = self.feed(anode, depth + 1)?;
                let amps = self.drawn(rail, volts)?;
                feeds.push([least - diode.drop_at(amps), volts]);
            }
        }
        let [span] = feeds[..] else { return None };
        (self.quiet(rail, stiff, depth) && !self.lifted(rail, span[1])).then_some(span)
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
        // The set voltage of the source that feeds the rail the walk began at, past it.
        let fed = (path.first()).map(|&rail| self.lines.fed_volts(rail));
        path.push(net);
        // What `ohms` to `to` passes, with `volts` across it at most.
        let mut through = |ohms: f64, volts: f64, to: NetId, driver: Option<PartId>| {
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
                // One that charges through a resistor takes all it passes.
                Model::Capacitor(c) => {
                    let still = self.lines.fixed(net) || c.capacitance.si.get() <= SMALL_FARADS;
                    if still { 0.0 } else { f64::INFINITY }
                }
                Model::Resistor(r) => match r.resistance.fixed() {
                    Some(ohms) => through(ohms.si.get(), volts, other(r.pins), None),
                    None => f64::INFINITY,
                },
                Model::Switch(switch) => through(
                    switch.on_resistance.si.get(),
                    volts,
                    other(switch.pins),
                    None,
                ),
                Model::Diode(d) | Model::Led(d) if d.pins[0] == net => {
                    through(d.series_resistance.si.get(), volts, d.pins[1], None)
                }
                Model::Diode(_) | Model::Led(_) => 0.0,
                Model::LinearRegulator(reg) if reg.pins[0] == net => {
                    let out = through(reg.dropout_resistance.si.get(), volts, reg.pins[1], None)
                        .min(reg.current_limit.si.get());
                    out * (1.0 + reg.ground_current_ratio.si.get()) + reg.quiescent_current.si.get()
                }
                Model::LinearRegulator(reg) if reg.pins[1] == net => 0.0,
                // The rail's own source feeds it. Any other may sink all that gets there.
                Model::VoltageSource(source) if source.pins == [net, NetId::GROUND] => {
                    let set = (source.voltage.as_steps()).map(|steps| steps.initial().si.get());
                    let own = fed.is_none_or(|fed| fed.is_some() && fed == set);
                    if own { 0.0 } else { f64::INFINITY }
                }
                Model::VoltageSource(source) if series(source) >= SIGNAL_OHMS => {
                    // Its other end sits at most its own voltage over this one.
                    let to = other(source.pins);
                    through(series(source), volts + most_volts(source), to, None)
                }
                Model::Chip(kind) => {
                    let Some(chip) = self.actives.iter().find(|chip| chip.part == Some(id)) else {
                        path.pop();
                        return f64::INFINITY;
                    };
                    let own = (chip.supply.iter().filter(|supply| supply.vcc == net))
                        .flat_map(|supply| supply.conductances.iter())
                        .fold(0.0, |most: f64, siemens| most.max(volts * siemens));
                    let device = match chip.draw {
                        Some((vcc, _)) if vcc == net => most_drawn(kind),
                        _ => 0.0,
                    };
                    // The bus's pins only pull low, and the reset pin only up, so those give what a
                    // low takes through the chip's own pull-ups there.
                    let pins: f64 = (chip.outputs.iter())
                        .filter(|output| output.vcc == net)
                        .map(|output| {
                            if self.bus.contains(&output.pin) || Some(output.pin) == self.reset {
                                volts / strongest_pull_up(output).unwrap_or(f64::INFINITY)
                            } else {
                                through(output.high.resistance, volts, output.pin, Some(id))
                            }
                        })
                        .sum();
                    own + device + pins
                }
                _ => f64::INFINITY,
            };
        }
        path.pop();
        amps
    }

    /// Whether something on `rail` but what feeds it may lift it over `volts`: a resistor, a switch or
    /// a diode from a fixed rail that isn't known to sit no higher, or a source that adds to it.
    fn lifted(&self, rail: NetId, volts: f64) -> bool {
        let higher = |net: NetId| {
            net != NetId::GROUND
                && self.lines.fixed(net)
                && rail_volts(self.netlist, self.lines, net).is_none_or(|from| from > volts)
        };
        self.on(rail).any(|(_, model)| match model {
            Model::VoltageSource(source) if source.pins != [rail, NetId::GROUND] => {
                source.pins[0] == rail || most_volts(source) > 0.0
            }
            // A diode to the rail is what feeds it.
            Model::Diode(diode) if diode.pins[1] == rail => false,
            Model::VoltageSource(_) => false,
            model => (self.link(model, rail)).is_some_and(|(to, _)| {
                let mut nets = vec![to];
                let mut k = 0;
                while let Some(&net) = nets.get(k) {
                    k += 1;
                    if net == rail || net == NetId::GROUND || self.bus.contains(&net) {
                        continue;
                    }
                    if higher(net) {
                        return true;
                    }
                    if !self.lines.fixed(net) {
                        for (_, model) in self.on(net) {
                            let to = self.link(model, net).map(|(to, _)| to);
                            nets.extend(to.filter(|to| !nets.contains(to)));
                        }
                    }
                }
                false
            }),
        })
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

/// Ampere, the most a chip of `kind` draws from its supply by its device's own draw. Infinite for a
/// kind not named here.
fn most_drawn(kind: &ChipModel) -> f64 {
    match kind {
        ChipModel::Bmp280(_) => Bmp280Sensor::amps(Load::Pressure),
        ChipModel::Bme280(_) => Bme280Sensor::amps(Load::Pressure),
        _ => f64::INFINITY,
    }
}

/// Ohm, the strongest pull-up `output`'s chip holds its pin up with.
pub(super) fn strongest_pull_up(output: &Output) -> Option<f64> {
    [output.pull_up, output.strong_pull_up]
        .into_iter()
        .flatten()
        .reduce(f64::min)
}

/// Volt, the most `source` puts its first pin over its second. Infinite for a waveform that is
/// neither steps nor serial.
fn most_volts(source: &VoltageSource) -> f64 {
    if let Some(steps) = source.voltage.as_steps() {
        let events = steps.events().iter().map(|event| event.to.si.get());
        events.fold(steps.initial().si.get(), f64::max)
    } else if let Some(serial) = source.voltage.as_serial() {
        serial.mark().si.get().max(serial.space().si.get())
    } else {
        f64::INFINITY
    }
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
