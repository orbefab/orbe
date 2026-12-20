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
//!   line has a pull-up, and every pull-up on it goes to one fixed rail other than ground.
//! - Each low reads low. The low each chip output on a line makes against the line's pull-ups,
//!   with the rail at its set voltage, is at most `VOL`, 0.4 V, the low an I2C output
//!   guarantees and every I2C input reads low (NXP UM10204, Rev. 7.0, Table 10). A target reads
//!   the line's released level through its own `SCL` and `SDA` watches, and takes no record
//!   while either reads low, as it would see no edge then.
//! - Each edge is fast and far from its limit. The edge check in `crate::edges` holds an I2C
//!   line to the rise time the specification allows for the mode its clock runs in. Both lines
//!   pass that check at Fast-mode or Fast-mode Plus with [`LONG_WIRING`] times their wiring, so
//!   at any clock up to that mode's top the check would neither warn nor mark them near. The
//!   resistance is the pull-ups alone, without a chip's own pull-up, which only speeds a rise,
//!   and the capacitance is the edge check's: each chip pin on the line and the scene's wiring.
//!
//! The master holds each transfer, as it starts, to the [`I2cHold`] its bus qualified with. Its
//! clock is at most the top of the fastest mode both lines meet. Past Fast-mode Plus the edge
//! check holds a line to a quarter of SCL's shortest gap, so on a bus that meets Fast-mode Plus a
//! faster transfer runs when each of its SCL levels is that long with [`LONG_WIRING`] times the
//! wiring. Each SCL level of every transfer also lets each line reach 0.7 of its supply,
//! [`TO_THRESHOLD`] time constants, within a quarter of it, and outlasts a target's data hold,
//! so every bit settles well before it is sampled. A transfer outside the hold is one the edge
//! check would warn on or mark near, or one whose bits might not settle, and it has no model on a
//! bus whose mode is fixed, so it ends the run with `chip.unsupported_setting`, `records_clock`.
//!
//! A bus whose lines warn or are near at Fast-mode keeps its edges for the whole run, so a
//! warning or a near mark there comes from real edges. That holds for a bus that meets only
//! Standard-mode too, so a sketch that raises its clock still gets the edge check's verdict.

use orbe_mcu::I2cHold;

use super::Mcu;
use crate::active::i2c::DATA_HOLD_PS;
use crate::active::route::NetLines;
use crate::active::{Chip, Core, I2cTake};
use crate::edges::{CLOCK_SLACK, I2cMode, LONG_WIRING, PIN_FARADS, RISE_30_70, TO_THRESHOLD};
use crate::netlist::{Model, NetId, Netlist, PartId};

/// The modes a bus may run as records in, fastest first.
const MODES: [I2cMode; 2] = [I2cMode::FastPlus, I2cMode::Fast];

/// SCL's shorter level at a mode's top clock, as a share of the period, that the build judges a
/// bus at. The ATmega328P's TWI bit table puts 0.45 of the period high, and IDF's timing for the
/// ESP32-S3 half. Each transfer is held to its own levels as it starts.
const SHORTER_SHARE: f64 = 0.45;

/// Volt, the most a low may sit above ground: `VOL` of an I2C output sinking 3 mA (NXP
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
/// marks it a sender. An ATmega328P's bus is its TWI's `SCL` and `SDA`. An ESP32-S3 routes its
/// ports to any pads, so each pair of its outputs on one target's `SCL` and `SDA` is a bus.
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
            Core::Mcu(Mcu::Esp32s3(_)) => {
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
        let mut armed = Vec::new();
        let mut hold: Option<I2cHold> = None;
        for (scl, sda) in buses {
            let Some(bus) = qualify(netlist, &lines, actives, k, [scl, sda]) else {
                continue;
            };
            // One hold for every bus of a chip: the strictest of them.
            hold = Some(match hold {
                None => bus,
                Some(other) => I2cHold {
                    min_period_ps: other.min_period_ps.max(bus.min_period_ps),
                    min_level_ps: other.min_level_ps.max(bus.min_level_ps),
                    past_modes_level_ps: (other.past_modes_level_ps)
                        .zip(bus.past_modes_level_ps)
                        .map(|(a, b)| a.max(b)),
                    target_hold_ps: other.target_hold_ps,
                },
            });
            armed.push((scl, sda));
        }
        let Some(hold) = hold else {
            continue;
        };
        let chip = &mut actives[k];
        match &mut chip.core {
            Core::Mcu(Mcu::Atmega328p(host)) => host.mcu.hold_i2c(hold),
            Core::Mcu(Mcu::Esp32s3(host)) => host.mcu.hold_i2c(&armed, hold),
            _ => unreachable!("only a master has an I2C bus"),
        }
        chip.sends = true;
    }
}

/// The `SCL` and `SDA` nets of each bus `chip` runs as records.
pub(crate) fn record_lines(chip: &Chip) -> Vec<[NetId; 2]> {
    let armed = match &chip.core {
        Core::Mcu(Mcu::Atmega328p(host)) if host.mcu.holds_i2c() => {
            let [scl, sda] = orbe_microchip::Bridge::twi_outputs();
            vec![(scl, sda)]
        }
        Core::Mcu(Mcu::Esp32s3(host)) => host.mcu.i2c_armed(),
        _ => Vec::new(),
    };
    (armed.into_iter())
        .map(|(scl, sda)| [chip.outputs[scl].pin, chip.outputs[sda].pin])
        .collect()
}

/// The hold of master `actives[k]`'s bus on its outputs `[scl, sda]`, when it qualifies to run
/// as records.
pub(crate) fn qualify(
    netlist: &Netlist,
    lines: &NetLines,
    actives: &[Chip],
    k: usize,
    outputs: [usize; 2],
) -> Option<I2cHold> {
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
    let mut worst_rc: f64 = 0.0;
    let mut worst_long: f64 = 0.0;
    for (lane, &net) in nets.iter().enumerate() {
        // The line holds the net alone, since every resistor on it ends on a fixed rail.
        if lines.line(net) != [net] {
            return None;
        }
        let mut siemens = 0.0;
        let mut rail: Option<NetId> = None;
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
                if other == NetId::GROUND || !lines.fixed(other) || rail.is_some_and(|r| r != other)
                {
                    return None;
                }
                rail = Some(other);
                siemens += 1.0 / ohms;
            }
        }
        let volts = rail_volts(netlist, rail?)?;
        let pull = 1.0 / siemens;
        // Each output on the line: the master's one pad, and the targets' own.
        let mut mine = 0;
        for (j, other) in actives.iter().enumerate() {
            for output in other.outputs.iter().filter(|output| output.pin == net) {
                if j == k {
                    mine += 1;
                } else if !targets.iter().any(|&(t, _, _)| t == j) {
                    return None;
                }
                let low = output.low.drop
                    + (volts - output.low.drop) * output.low.resistance
                        / (output.low.resistance + pull);
                if low > VOL {
                    return None;
                }
            }
        }
        if mine != 1 {
            return None;
        }
        chips.sort_unstable();
        chips.dedup();
        let pins: f64 = (chips.iter())
            .map(|&part| netlist.pin_farads(part).unwrap_or(PIN_FARADS))
            .sum();
        let wiring = netlist.wiring(net);
        worst_rc = worst_rc.max(pull * (pins + wiring));
        worst_long = worst_long.max(pull * (pins + LONG_WIRING * wiring));
    }
    let mode = MODES.into_iter().find(|mode| {
        let shorter = SHORTER_SHARE / mode.max_hz();
        RISE_30_70 * worst_long <= mode.rise() && TO_THRESHOLD * worst_rc <= shorter / 4.0
    })?;
    let ps = |seconds: f64| (seconds * 1e12).ceil() as u64;
    let min_level_ps = ps(4.0 * TO_THRESHOLD * worst_rc).max(DATA_HOLD_PS + 1);
    Some(I2cHold {
        min_period_ps: ps(1.0 / (mode.max_hz() * (1.0 + CLOCK_SLACK))),
        min_level_ps,
        // Past Fast-mode Plus the edge check holds a line to a quarter of SCL's shortest gap.
        past_modes_level_ps: (mode == I2cMode::FastPlus)
            .then(|| ps(4.0 * TO_THRESHOLD * worst_long).max(min_level_ps)),
        target_hold_ps: DATA_HOLD_PS,
    })
}

/// Volt, the set voltage of fixed rail `net` over ground: a steady voltage source's, or a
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
