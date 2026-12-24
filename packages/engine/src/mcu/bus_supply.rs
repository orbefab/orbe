//! Which supplies stand for the whole run, fixed when the run is built.
//!
//! An I2C bus's supplies are the rail of each pull-up on it and the supply of each chip on it.
//! While they all stand, each chip on the bus answers and the lines read high or low for every
//! one of them. Once a supply falls, a dead module pulls the lines to a level between the two,
//! or the master talks to a chip that no longer answers. Records carry none of that, so a bus
//! runs as records only when each of its supplies stands.
//!
//! The answer comes from the netlist alone. A supply stands when a voltage source with one
//! level for the whole run feeds it through parts that always conduct:
//!
//! - a diode, an inductor, or a resistor up to [`SERIES_OHMS`], such as a fuse or a battery's
//!   own resistance, or a source's,
//! - a linear regulator, while everything on its output together draws less than its current
//!   limit.
//!
//! So a switch, a relay's contact, a transistor or a source with a schedule anywhere on the way
//! means it may fall, and so does a load past what a regulator gives. Each load counts at the
//! most it can draw, with each switch and transistor on. A load with no bound here counts as
//! too much.

use crate::active::Chip;
use crate::chip::LinearRegulator;
use crate::netlist::{Chip as ChipModel, Model, NetId, Netlist, PartId};
use crate::semiconductor::Junction;

/// Ohm, the most a resistor that only carries a supply has.
const SERIES_OHMS: f64 = 10.0;

/// Volt, more than a diode on a supply drops.
const DIODE_DROP: f64 = 1.0;

/// The share of a regulator's current limit its loads may reach.
const LIMIT_SHARE: f64 = 0.95;

/// Ampere, over every step of a BMP280's or a BME280's measurement.
const BMP280_A: f64 = 1e-3;

/// The netlist's supplies and what loads them.
pub(crate) struct Supplies<'a> {
    netlist: &'a Netlist,
    actives: &'a [Chip],
}

impl<'a> Supplies<'a> {
    pub(crate) fn new(netlist: &'a Netlist, actives: &'a [Chip]) -> Supplies<'a> {
        Supplies { netlist, actives }
    }

    /// Volt over ground, the least `net` stands at through the run. `None` when it may fall, as
    /// the module says.
    pub(crate) fn least(&self, net: NetId) -> Option<f64> {
        self.least_past(net, &mut vec![])
    }

    fn least_past(&self, net: NetId, seen: &mut Vec<NetId>) -> Option<f64> {
        if net == NetId::GROUND {
            return Some(0.0);
        }
        if seen.contains(&net) {
            return None;
        }
        seen.push(net);
        let mut most: Option<f64> = None;
        for (id, part) in self.netlist.parts() {
            let mut from = |up: NetId| self.least_past(up, seen);
            // What a resistance on the way leaves of `volts`, under every load past it.
            let behind = |volts: f64, ohms: f64| {
                let amps = self.drawn(net, volts + DIODE_DROP, id, &mut vec![])?;
                Some(volts - amps * ohms).filter(|&left| left > 0.0)
            };
            let volts = match &part.model {
                Model::VoltageSource(source) if source.pins[0] == net => {
                    let level = source.voltage.as_steps();
                    let level = level.filter(|level| level.events().is_empty());
                    let volts = level
                        .and_then(|level| Some(from(source.pins[1])? + level.initial().si.get()));
                    match source.series_resistance.as_ref().map(|ohms| ohms.si.get()) {
                        None => volts,
                        Some(ohms) if ohms <= SERIES_OHMS => {
                            volts.and_then(|volts| behind(volts, ohms))
                        }
                        Some(_) => None,
                    }
                }
                Model::LinearRegulator(regulator) if grounded(regulator, net) => {
                    from(regulator.pins[0]).and_then(|input| {
                        let set = regulator.output_voltage.si.get();
                        let amps = self.drawn(net, set, id, &mut vec![])?;
                        if amps >= LIMIT_SHARE * regulator.current_limit.si.get() {
                            return None;
                        }
                        let drop = regulator.dropout_voltage.si.get()
                            + amps * regulator.dropout_resistance.si.get();
                        let droop = amps * regulator.output_resistance.si.get();
                        Some((set - droop).min(input - drop))
                    })
                }
                Model::Diode(diode) if diode.pins[1] == net => {
                    from(diode.pins[0]).map(|volts| volts - DIODE_DROP)
                }
                Model::Inductor(coil) if coil.pins.contains(&net) => from(other(coil.pins, net))
                    .and_then(|volts| behind(volts, coil.series_resistance.si.get())),
                Model::Resistor(resistor) if resistor.pins.contains(&net) => {
                    let ohms = resistor.resistance.fixed().map(|ohms| ohms.si.get());
                    let up = other(resistor.pins, net);
                    (ohms.filter(|&ohms| ohms <= SERIES_OHMS && up != NetId::GROUND))
                        .and_then(|ohms| behind(from(up)?, ohms))
                }
                _ => None,
            };
            most = match (most, volts) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
        }
        most.filter(|&volts| volts > 0.0)
    }

    /// Ampere, at least what `rail` takes from another supply that pushes into it at its own
    /// level, `volts` over ground. A source takes any current. A regulator takes none, so there
    /// it is what resistors to ground, and through one LED or diode to ground, always draw.
    pub(crate) fn takes(&self, rail: NetId, volts: f64) -> f64 {
        let mut sum = 0.0;
        for (_, part) in self.netlist.parts() {
            match &part.model {
                Model::VoltageSource(source) if source.pins == [rail, NetId::GROUND] => {
                    return f64::INFINITY;
                }
                Model::Resistor(resistor) if resistor.pins.contains(&rail) => {
                    let Some(ohms) = resistor.resistance.fixed() else {
                        continue;
                    };
                    let amps = volts / ohms.si.get();
                    sum += match other(resistor.pins, rail) {
                        NetId::GROUND => amps,
                        next => self.lit(next, volts, ohms.si.get()),
                    };
                }
                _ => {}
            }
        }
        sum
    }

    /// Ampere, at least what `ohms` from `volts` pass through a junction from `net` to ground.
    /// 0 when more than that junction and the resistor sit on `net`.
    fn lit(&self, net: NetId, volts: f64, ohms: f64) -> f64 {
        let on = self.netlist.parts().map(|(_, part)| &part.model);
        let on: Vec<&Model> = on.filter(|model| model.pins().contains(&net)).collect();
        let junction = on.iter().find_map(|model| match model {
            Model::Led(junction) | Model::Diode(junction)
                if junction.pins == [net, NetId::GROUND] =>
            {
                Some(junction)
            }
            _ => None,
        });
        let (Some(junction), 2) = (junction, on.len()) else {
            return 0.0;
        };
        // Its forward voltage at more current than flows is more than it has.
        let ohms = ohms + junction.series_resistance.si.get();
        let nvt = junction.emission_coefficient.si.get() * Junction::VT;
        let forward = nvt * libm::log1p(volts / ohms / junction.saturation_current.si.get());
        ((volts - forward) / ohms).max(0.0)
    }

    /// Ampere, the most the parts on `net` but `from` pass out of it with `net` at up to `volts`
    /// over ground. A part that joins two nets passes what the net past it does. `None` without
    /// a bound, as at ground, at another supply or at a part this has no bound for.
    fn drawn(&self, net: NetId, volts: f64, from: PartId, seen: &mut Vec<NetId>) -> Option<f64> {
        if net == NetId::GROUND {
            return None;
        }
        if seen.contains(&net) {
            return Some(0.0);
        }
        seen.push(net);
        let mut sum = 0.0;
        for (id, part) in self.netlist.parts() {
            if id == from || !part.model.pins().contains(&net) {
                continue;
            }
            let mut past = |next: NetId| self.drawn(next, volts, id, seen);
            sum += match &part.model {
                Model::Capacitor(_) => 0.0,
                Model::Resistor(resistor) => volts / resistor.resistance.fixed()?.si.get(),
                Model::Potentiometer(pot) => {
                    // `Potentiometer::PINS` puts the wiper between the ends of the track.
                    let [a, wiper, b] = pot.pins;
                    let track = volts / pot.resistance.si.get();
                    if wiper == net {
                        return None;
                    }
                    debug_assert!(a == net || b == net);
                    track + past(wiper)?
                }
                // Stalled, or turning against its supply at full speed.
                Model::DcMotor(motor) => 2.0 * volts / motor.resistance.si.get(),
                Model::Relay(relay) => match relay.pins {
                    [a, b, ..] if a == net || b == net => volts / relay.coil_resistance.si.get(),
                    [_, _, com, no, nc] => past(com)? + past(no)? + past(nc)?,
                },
                // A signal's, such as a USB bridge's line, which its own resistance limits. One
                // straight over ground is another supply.
                Model::VoltageSource(source) => {
                    let next = other(source.pins, net);
                    let level = source.voltage.as_steps().map(|steps| {
                        let set = steps.events().iter().map(|event| &event.to);
                        // A host can also set it anew, up to the rail.
                        (set.chain([steps.initial()]))
                            .fold(volts, |most, level| most.max(level.si.get().abs()))
                    });
                    match (&source.series_resistance, level) {
                        (Some(ohms), Some(level)) => {
                            let most = (volts + level) / ohms.si.get();
                            (self.drawn(next, volts + level, id, &mut seen.to_vec()))
                                .map_or(most, |amps| amps.min(most))
                        }
                        _ => past(next)?,
                    }
                }
                Model::Switch(switch) => past(other(switch.pins, net))?,
                Model::Inductor(inductor) => past(other(inductor.pins, net))?,
                // Its own resistance limits what it passes on, so what it reaches counts again
                // where another path from the net reaches it.
                Model::Led(junction) | Model::Diode(junction) => match junction.pins {
                    [anode, cathode] if anode == net => {
                        let most = volts / junction.series_resistance.si.get();
                        (self.drawn(cathode, volts, id, &mut seen.to_vec()))
                            .map_or(most, |amps| amps.min(most))
                    }
                    _ => 0.0,
                },
                Model::Nmos(_) | Model::Pmos(_) => match *part.model.pins() {
                    [_, gate, _] if gate == net => 0.0,
                    [drain, _, source] => past(other([drain, source], net))?,
                    _ => return None,
                },
                Model::Npn(_) | Model::Pnp(_) => {
                    let mut sum = 0.0;
                    for &pin in part.model.pins() {
                        sum += past(pin)?;
                    }
                    sum
                }
                Model::AnalogTempSensor(sensor) => match sensor.pins {
                    [vcc, out, _] if vcc == net => sensor.quiescent_current.si.get() + past(out)?,
                    _ => 0.0,
                },
                Model::LinearRegulator(regulator) if regulator.pins[0] == net => {
                    let idle = regulator.quiescent_current.si.get();
                    let ratio = regulator.ground_current_ratio.si.get();
                    idle + (1.0 + ratio) * past(regulator.pins[1])?
                }
                // A regulator's output only gives.
                Model::LinearRegulator(regulator) if regulator.pins[1] == net => 0.0,
                Model::Chip(model) => self.chip(id, model, net, volts, seen)?,
                _ => return None,
            };
        }
        Some(sum)
    }

    /// Ampere, the most chip `part` passes out of `net`: its own draw and what its outputs
    /// source where `net` supplies it, and what its low sides sink where its outputs are on it.
    fn chip(
        &self,
        part: PartId,
        model: &ChipModel,
        net: NetId,
        volts: f64,
        seen: &[NetId],
    ) -> Option<f64> {
        let mut sum = 0.0;
        for chip in self.actives.iter().filter(|chip| chip.part == Some(part)) {
            if let Some(supply) = chip.supply.as_ref().filter(|supply| supply.vcc == net) {
                sum += volts * supply.conductances.iter().copied().fold(0.0, f64::max);
            }
            if chip.draw.is_some_and(|(vcc, _)| vcc == net) {
                sum += most_amps(model)?;
            }
            for output in &chip.outputs {
                if output.pin == net {
                    sum += volts / output.low.resistance;
                } else if output.vcc == net && self.netlist.wired(output.pin) {
                    // The output limits what it passes on, so what it reaches counts again where
                    // another path from the rail reaches it.
                    let most = volts / output.high.resistance;
                    sum += (self.drawn(output.pin, volts, part, &mut seen.to_vec()))
                        .map_or(most, |amps| amps.min(most));
                }
            }
        }
        Some(sum)
    }

    /// The supplies of `chip`, which its outputs and its ratings name, each over ground. `None`
    /// when one is over another net.
    pub(crate) fn of(&self, chip: &Chip) -> Option<Vec<NetId>> {
        let mut pairs: Vec<(NetId, NetId)> = (chip.outputs.iter())
            .map(|output| (output.vcc, output.gnd))
            .collect();
        pairs.extend(chip.supply.as_ref().map(|supply| (supply.vcc, supply.gnd)));
        pairs.extend(chip.draw);
        if let Model::Chip(model) = &self.netlist.part(chip.part?).model
            && let Some(ratings) = crate::chip::pin_ratings(model)
        {
            pairs.push((ratings.vcc.1, ratings.gnd.1));
            pairs.extend(ratings.supply_mins.iter().map(|min| (min.net, min.gnd)));
        }
        let mut nets = Vec::new();
        for (vcc, gnd) in pairs {
            if gnd != NetId::GROUND {
                return None;
            }
            if !nets.contains(&vcc) {
                nets.push(vcc);
            }
        }
        Some(nets)
    }
}

/// Whether `regulator` makes `rail` over ground.
fn grounded(regulator: &LinearRegulator, rail: NetId) -> bool {
    regulator.pins[1] == rail && regulator.pins[2] == NetId::GROUND
}

/// The end of a two-ended part that is not `net`.
fn other(ends: [NetId; 2], net: NetId) -> NetId {
    if ends[0] == net { ends[1] } else { ends[0] }
}

/// Ampere, the most a device draws from its supply on its own. `None` for one with no bound
/// here.
fn most_amps(chip: &ChipModel) -> Option<f64> {
    use crate::device;
    let sum = |values: &[&crate::netlist::Value]| values.iter().map(|value| value.si.get()).sum();
    Some(match chip {
        ChipModel::Ssd1306(dev) | ChipModel::Sh1106(dev) => dev.draw.as_ref().map_or(0.0, |draw| {
            sum(&[&draw.logic_current, &draw.all_lit_current])
        }),
        ChipModel::Hd44780I2c(dev) => (dev.draw.as_ref()).map_or(0.0, |draw| {
            sum(&[&draw.logic_current, &draw.backlight_current])
        }),
        ChipModel::Ws2812(chain) => chain.draw.as_ref().map_or(0.0, |draw| {
            let led = draw.idle_current.si.get() + 3.0 * draw.channel_current.si.get();
            f64::from(chain.leds) * led
        }),
        ChipModel::Bmp280(_) | ChipModel::Bme280(_) => BMP280_A,
        ChipModel::Mpu6050(_) => device::mpu6050::model::MEASURING_A,
        ChipModel::Dht22(_) => device::dht22::model::MEASURING_CURRENT_A,
        ChipModel::Ds18b20(_) => device::ds18b20::model::ACTIVE_CURRENT_A,
        ChipModel::HcSr04(_) => device::hc_sr04::model::WORKING_CURRENT_A,
        _ => return None,
    })
}
