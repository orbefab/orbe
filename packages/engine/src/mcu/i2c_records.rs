//! Which I2C buses run as records, fixed when the run is built.
//!
//! A master's I2C bus runs as records when the records give the same answer its pin edges
//! would. Then the master runs its bit table as before but moves no pad, and each bus event a
//! target acts on goes to the targets as an `I2c` record, which they take through the same calls
//! their pin-level engine makes. A bus that does not qualify runs on its edges for the whole
//! run. A master's bus qualifies when all of these hold.
//!
//! - Its lines hold nothing else. On its `SCL` net sit only the master's `SCL` pin, I2C
//!   targets' `SCL` pins and pull-up resistors, and on its `SDA` net the same with `SDA`. Each
//!   line has a pull-up, and every pull-up on it goes to a fixed rail other than ground.
//!   Modules with a regulator of their own each pull it up to their own rail.
//! - Its supplies stand for the whole run, as [`bus_supply`](super::bus_supply) says. They are
//!   the rails of its pull-ups and the supplies of the chips on it. So no module on it is dead
//!   or fades while the bus runs.
//! - Each low reads low. The line's released level counts its pull-up resistors, with each
//!   rail at its set voltage, and each chip output's own pull-up on it to its supply, such as the
//!   ATmega328P's that `Wire.begin()` turns on. The low each chip output on the line makes
//!   against that is at most `VOL`, 0.4 V, the low an I2C output
//!   guarantees and every I2C input reads low (NXP UM10204, Rev. 7.0, Table 10).
//! - Each high reads high. With each rail at the least it stands at and no chip's own pull-up
//!   on, the released level is above every `VIH` on the line. A line between the levels reads
//!   as it did last, and warns, which only its edges show. A target still reads the line
//!   through its own `SCL` and `SDA` watches, and takes no record while either reads low, as it
//!   would see no edge then.
//! - The released level keeps every pin on the line inside its window, out of its near band. A
//!   pin's `rating.voltage` counts how long the line sits past its ceiling, and a records line
//!   sits high through every transfer, so a line whose level is past or near a ceiling keeps
//!   its edges.
//! - Of several rails, none can float past a limit. A regulator only gives, so a line's other
//!   pull-ups push its rail up while it draws less than they pass in. The lows of a busy bus
//!   pull such a rail back down on its edges, which records do not. So the level the rail can
//!   float to keeps each chip on it, and on the line, out of the near band of its ceiling. A
//!   bus with one rail does not have this check. There a module that draws nothing, on a bus
//!   that is always busy, reads its rail as an idle bus would leave it.
//!
//! A bus that runs as records still gets the edge check's verdict. Each record carries the
//! level changes a pin-level bus would have made on SCL and SDA, at their times, and the run
//! hands them to `crate::edges` as the edges of those lines. So a clock past a line's I2C mode
//! warns `net.slow_edge` or marks the line near as it does on edges, at the same time.
//!
//! A pin-level target moves SDA [`DATA_HOLD_PS`] after each SCL fall. A transfer whose SCL low is
//! not longer than that breaks the target's hold on its edges, which records do not show, so the
//! master holds each transfer, as it starts, to an SCL low longer than the hold, its
//! [`I2cHold`]. That is a clock past about 1.6 MHz. A transfer outside it has no model on a bus
//! whose mode is fixed, so it ends the run with `chip.unsupported_setting`, `records_clock`.
//!
//! The master's I2C hardware runs the pins only while it is on: an ATmega328P's TWI while `TWEN`
//! is set, and an ESP32's or an ESP32-S3's port while the GPIO matrix routes its signals out on
//! the pads. Otherwise they are plain pins and move as ever, so [`record_lines`] names a bus only
//! while its hardware runs it.

use orbe_mcu::I2cHold;

use super::Mcu;
use super::bus_supply::Supplies;
use crate::active::i2c::DATA_HOLD_PS;
use crate::active::route::NetLines;
use crate::active::{Chip, Core, I2cTake, Output};
use crate::mna::Node;
use crate::netlist::{Model, NetId, Netlist, PartId};
use crate::ratings::{Ceiling, PinRatings};

/// The hold every bus that runs as records takes: an SCL low longer than a target's data hold.
pub(crate) const HOLD: I2cHold = I2cHold {
    min_low_ps: DATA_HOLD_PS + 1,
    target_hold_ps: DATA_HOLD_PS,
};

/// The share of a pin's window, past its ceiling's rail margin or its fixed limit, that is its
/// near band, as `docs/engine/bars.md` sets it.
const NEAR: f64 = 0.1;

/// Volt, the most a low may sit above ground, `VOL` of an I2C output sinking 3 mA (NXP
/// UM10204, Rev. 7.0, Table 10).
const VOL: f64 = 0.4;

/// Sets each I2C target's [`I2cTake`], from the watches its engine reads as `SCL` and `SDA`.
pub(crate) fn take_i2c(netlist: &Netlist, actives: &mut [Chip]) {
    for chip in actives.iter_mut() {
        let (Some(part), Some(bus)) = (chip.part, chip.core.i2c_bus()) else {
            continue;
        };
        let model = &netlist.part(part).model;
        let pin = |watch: usize| {
            let (name, _) = chip.signals.iter().find(|(_, w)| *w == watch)?;
            (model.pin_names().iter()).position(|pin| pin == name)
        };
        if let (Some(scl), Some(sda)) = (pin(bus.scl), pin(bus.sda)) {
            chip.takes.i2c = Some(I2cTake {
                scl: model.pins()[scl],
                sda: model.pins()[sda],
                pins: [scl, sda],
            });
        }
    }
}

/// Arms each master whose I2C bus qualifies to run it as records, as the module says, and
/// marks it a sender. An ATmega328P's bus is its TWI's `SCL` and `SDA`. An ESP32 and an ESP32-S3
/// route their ports to any pads, so each pair of outputs on one target's `SCL` and `SDA` is a
/// bus.
pub(crate) fn hold_i2c(netlist: &Netlist, actives: &mut [Chip]) {
    if !actives.iter().any(|chip| chip.takes.i2c.is_some()) {
        return;
    }
    let lines = NetLines::new(netlist);
    for k in 0..actives.len() {
        let chip = &actives[k];
        let buses: Vec<(usize, usize)> = match &chip.core {
            Core::Mcu(Mcu::Atmega328p(_)) => {
                let [scl, sda] = orbe_microchip::Bridge::twi_outputs();
                vec![(scl, sda)]
            }
            Core::Mcu(Mcu::Esp32(_) | Mcu::Esp32s3(_)) => {
                let mut pairs = Vec::new();
                for take in actives.iter().filter_map(|other| other.takes.i2c) {
                    let on = |net: NetId| {
                        let mut found = (chip.outputs.iter().enumerate())
                            .filter(|(_, output)| output.pin == net)
                            .map(|(o, _)| o);
                        found.next().filter(|_| found.next().is_none())
                    };
                    if let (Some(scl), Some(sda)) = (on(take.scl), on(take.sda))
                        && !pairs.contains(&(scl, sda))
                    {
                        pairs.push((scl, sda));
                    }
                }
                pairs
            }
            _ => continue,
        };
        let armed: Vec<(usize, usize)> = (buses.into_iter())
            .filter(|&(scl, sda)| qualify(netlist, &lines, actives, k, [scl, sda]))
            .collect();
        if armed.is_empty() {
            continue;
        }
        let chip = &mut actives[k];
        match &mut chip.core {
            Core::Mcu(Mcu::Atmega328p(host)) => host.mcu.hold_i2c(HOLD),
            Core::Mcu(Mcu::Esp32(host)) => host.mcu.hold_i2c(&armed, HOLD),
            Core::Mcu(Mcu::Esp32s3(host)) => host.mcu.hold_i2c(&armed, HOLD),
            _ => unreachable!("only a master has an I2C bus"),
        }
        chip.sends = true;
    }
}

/// The `SCL` and `SDA` nets of each bus the build armed `chip` to run as records, whether or
/// not its hardware runs it.
pub(crate) fn armed_lines(chip: &Chip) -> Vec<[NetId; 2]> {
    let armed = match &chip.core {
        Core::Mcu(Mcu::Atmega328p(host)) if host.mcu.holds_i2c() => {
            let [scl, sda] = orbe_microchip::Bridge::twi_outputs();
            vec![(scl, sda)]
        }
        Core::Mcu(Mcu::Esp32(host)) => host.mcu.i2c_armed(),
        Core::Mcu(Mcu::Esp32s3(host)) => host.mcu.i2c_armed(),
        _ => Vec::new(),
    };
    nets_of(chip, armed)
}

/// The `SCL` and `SDA` nets of each bus `chip`, with `core` its core now, runs as records now:
/// an armed bus its I2C hardware drives.
pub(crate) fn record_lines(chip: &Chip, core: &Core) -> Vec<[NetId; 2]> {
    let driven = match core {
        Core::Mcu(Mcu::Atmega328p(host)) if host.mcu.runs_i2c_records() => {
            let [scl, sda] = orbe_microchip::Bridge::twi_outputs();
            vec![(scl, sda)]
        }
        Core::Mcu(Mcu::Esp32(host)) => host.mcu.i2c_driven(),
        Core::Mcu(Mcu::Esp32s3(host)) => host.mcu.i2c_driven(),
        _ => Vec::new(),
    };
    nets_of(chip, driven)
}

fn nets_of(chip: &Chip, outputs: Vec<(usize, usize)>) -> Vec<[NetId; 2]> {
    (outputs.into_iter())
        .map(|(scl, sda)| [chip.outputs[scl].pin, chip.outputs[sda].pin])
        .collect()
}

/// Whether master `actives[k]`'s bus on its outputs `[scl, sda]` qualifies to run as records.
pub(crate) fn qualify(
    netlist: &Netlist,
    lines: &NetLines,
    actives: &[Chip],
    k: usize,
    outputs: [usize; 2],
) -> bool {
    bus_qualifies(netlist, lines, actives, k, outputs).is_some()
}

fn bus_qualifies(
    netlist: &Netlist,
    lines: &NetLines,
    actives: &[Chip],
    k: usize,
    outputs: [usize; 2],
) -> Option<()> {
    let chip = &actives[k];
    let master = chip.part?;
    let nets = outputs.map(|o| chip.outputs[o].pin);
    if nets[0] == nets[1]
        || nets
            .iter()
            .any(|&net| lines.fixed(net) || !netlist.wired(net))
    {
        return None;
    }
    // The targets on both lines, by chip index.
    let targets: Vec<(usize, PartId, [usize; 2])> = (actives.iter().enumerate())
        .filter(|&(j, _)| j != k)
        .filter_map(|(j, other)| Some((j, other.part?, other.takes.i2c?)))
        .filter(|(_, _, take)| [take.scl, take.sda] == nets)
        .map(|(j, part, take)| (j, part, take.pins))
        .collect();
    if targets.is_empty() {
        return None;
    }
    let supplies = Supplies::new(netlist, actives);
    for j in targets.iter().map(|&(j, ..)| j).chain([k]) {
        for rail in supplies.of(&actives[j])? {
            supplies.least(rail)?;
        }
    }
    let mut pulls: Vec<Pull> = Vec::new();
    for (lane, &net) in nets.iter().enumerate() {
        // The line holds the net alone, since every resistor on it ends on a fixed rail.
        if lines.line(net) != [net] {
            return None;
        }
        // The pull-ups' conductance, and the current they pass into the line held at 0 V.
        let (mut siemens, mut amps) = (0.0, 0.0);
        // The current with each rail at the least it stands at.
        let mut least_amps = 0.0;
        let mut chips: Vec<PartId> = vec![master];
        for (id, part) in netlist.parts() {
            for (pin, &on) in part.model.pins().iter().enumerate() {
                if on != net || id == master {
                    continue;
                }
                if let Some(&(_, t, pins)) = targets.iter().find(|&&(_, t, _)| t == id) {
                    if pins[lane] != pin {
                        return None;
                    }
                    chips.push(t);
                    continue;
                }
                let Model::Resistor(resistor) = &part.model else {
                    return None;
                };
                let other = resistor.pins[1 - pin];
                let ohms = resistor.resistance.fixed()?.si.get();
                if other == NetId::GROUND || !lines.fixed(other) {
                    return None;
                }
                least_amps += supplies.least(other)? / ohms;
                let volts = rail_volts(netlist, other)?;
                pulls.push(Pull {
                    net,
                    rail: Some(other),
                    volts,
                    ohms,
                });
                amps += volts / ohms;
                siemens += 1.0 / ohms;
            }
        }
        if siemens == 0.0 {
            return None;
        }
        let least = least_amps / siemens;
        if !(targets.iter().map(|&(j, ..)| j).chain([k]))
            .all(|j| reads_high(netlist, &actives[j], net, least))
        {
            return None;
        }
        // The line's released level, its Thevenin source, from the resistors to their rails and
        // each output's own pull-up to its chip's supply, such as the ATmega328P's that
        // `Wire.begin()` turns on.
        let mut on: Vec<(&Output, f64)> = Vec::new();
        // Each output on the line, the master's one pad and the targets' own.
        let mut mine = 0;
        for (j, other) in actives.iter().enumerate() {
            for output in other.outputs.iter().filter(|output| output.pin == net) {
                if j == k {
                    mine += 1;
                } else if !targets.iter().any(|&(t, _, _)| t == j) {
                    return None;
                }
                let strongest = match (output.pull_up, output.strong_pull_up) {
                    (Some(weak), Some(strong)) => Some(weak.min(strong)),
                    (weak, strong) => weak.or(strong),
                };
                if let Some(ohms) = strongest {
                    let volts = rail_volts(netlist, output.vcc)?;
                    pulls.push(Pull {
                        net,
                        rail: None,
                        volts,
                        ohms,
                    });
                    amps += volts / ohms;
                    siemens += 1.0 / ohms;
                }
                on.push((output, other.core.weakest(output.low.resistance)));
            }
        }
        if mine != 1 {
            return None;
        }
        let volts = amps / siemens;
        let pull = 1.0 / siemens;
        for (output, ohms) in on {
            let low = output.low.drop + (volts - output.low.drop) * ohms / (ohms + pull);
            if low > VOL {
                return None;
            }
        }
        // Each chip pin on the line keeps the released level out of its window's near band.
        for &part in &chips {
            let Model::Chip(chip) = &netlist.part(part).model else {
                continue;
            };
            let Some(ratings) = crate::chip::pin_ratings(chip) else {
                continue;
            };
            if !keeps_under(netlist, &ratings, net, volts) {
                return None;
            }
        }
    }
    rails_hold(netlist, &supplies, &pulls).then_some(())
}

/// Whether `volts` on `net` is under the near band of every ceiling `ratings` puts on it. A
/// ceiling over the supply moves with it, so on the supply's own net there is none.
fn keeps_under(netlist: &Netlist, ratings: &PinRatings, net: NetId, volts: f64) -> bool {
    let windows = ratings.windows.iter().filter(|window| window.net == net);
    let mut ceilings = windows.filter_map(|window| match window.above? {
        Ceiling::Fixed(limit) => Some(Some(limit * (1.0 - NEAR))),
        Ceiling::OverSupply(_) if ratings.vcc.1 == net => None,
        Ceiling::OverSupply(margin) => {
            Some(rail_volts(netlist, ratings.vcc.1).map(|vcc| vcc + margin * (1.0 - NEAR)))
        }
    });
    let max = (ratings.supply_max.as_ref()).filter(|max| max.net == net);
    ceilings.all(|ceiling| ceiling.is_some_and(|ceiling| volts <= ceiling))
        && max.is_none_or(|max| volts <= max.max * (1.0 - NEAR))
}

/// A pull-up on one of the bus's lines.
struct Pull {
    net: NetId,
    /// The rail a pull-up resistor goes to. `None` for a chip output's own.
    rail: Option<NetId>,
    /// Volt, the set voltage of its rail.
    volts: f64,
    ohms: f64,
}

/// Whether no rail of `pulls` can float past a limit, as the module says.
fn rails_hold(netlist: &Netlist, supplies: &Supplies, pulls: &[Pull]) -> bool {
    let mut rails: Vec<(NetId, f64)> = Vec::new();
    for pull in pulls {
        if let Some(rail) = pull.rail
            && !rails.iter().any(|&(seen, _)| seen == rail)
        {
            rails.push((rail, pull.volts));
        }
    }
    if rails.len() < 2 {
        return true;
    }
    // A rail holds its level when it takes the most the lines can push into it.
    let holds = |&(rail, volts): &(NetId, f64)| {
        let lines: Vec<NetId> = (pulls.iter().filter(|pull| pull.rail == Some(rail)))
            .map(|pull| pull.net)
            .collect();
        let push: f64 = (pulls.iter())
            .filter(|pull| pull.rail != Some(rail) && lines.contains(&pull.net))
            .map(|pull| (pull.volts - volts).max(0.0) / pull.ohms)
            .sum();
        push <= supplies.takes(rail, volts)
    };
    let floating: Vec<(NetId, f64)> = rails.into_iter().filter(|rail| !holds(rail)).collect();
    // A floating rail follows its lines, which the pull-ups that hold set between them.
    floating.iter().all(|&(rail, set)| {
        let mut most = set;
        for line in pulls.iter().filter(|pull| pull.rail == Some(rail)) {
            let (mut siemens, mut amps) = (0.0, 0.0);
            for pull in pulls.iter().filter(|pull| pull.net == line.net) {
                if !floating.iter().any(|&(net, _)| pull.rail == Some(net)) {
                    siemens += 1.0 / pull.ohms;
                    amps += pull.volts / pull.ohms;
                }
            }
            // With none that hold, no line is above the highest of them.
            most = most.max(if siemens > 0.0 {
                amps / siemens
            } else {
                pulls.iter().map(|pull| pull.volts).fold(set, f64::max)
            });
        }
        netlist.parts().all(|(_, part)| match &part.model {
            Model::Chip(chip) => crate::chip::pin_ratings(chip).is_none_or(|ratings| {
                keeps_under(netlist, &ratings, rail, most)
                    && (pulls.iter().filter(|pull| pull.rail == Some(rail)))
                        .all(|pull| keeps_under(netlist, &ratings, pull.net, most))
            }),
            _ => true,
        })
    })
}

/// Whether each input of `chip` on `net` reads `volts` high, over the sheet's `VIH` where it
/// names one, with the chip's supply at its set voltage.
fn reads_high(netlist: &Netlist, chip: &Chip, net: NetId, volts: f64) -> bool {
    let line = Node::from(net);
    chip.watches.iter().all(|watch| {
        let rise = (watch.guaranteed.as_ref()).map_or(&watch.rise, |sheet| &sheet.rise);
        if !rise.terms.iter().any(|&(node, _)| node == line) {
            return true;
        }
        let mut sum = -rise.offset;
        for &(node, share) in &rise.terms {
            let at = if node == line {
                Some(volts)
            } else {
                let supply = netlist.nets().find(|&(net, _)| Node::from(net) == node);
                supply.and_then(|(net, _)| match net {
                    NetId::GROUND => Some(0.0),
                    _ => rail_volts(netlist, net),
                })
            };
            // A form that also reads a net with no set voltage is not a bus input's.
            let Some(at) = at else { return true };
            sum += share * at;
        }
        sum > 0.0
    })
}

/// Volt, the set voltage of fixed rail `net` over ground, a steady voltage source's or a
/// linear regulator's output. `None` for any other rail.
fn rail_volts(netlist: &Netlist, net: NetId) -> Option<f64> {
    netlist.parts().find_map(|(_, part)| match &part.model {
        Model::VoltageSource(source)
            if source.pins == [net, NetId::GROUND]
                && source
                    .voltage
                    .as_steps()
                    .is_some_and(|s| s.events().is_empty()) =>
        {
            Some(source.voltage.as_steps()?.initial().si.get())
        }
        Model::LinearRegulator(regulator)
            if regulator.pins[1] == net && regulator.pins[2] == NetId::GROUND =>
        {
            Some(regulator.output_voltage.si.get())
        }
        _ => None,
    })
}
