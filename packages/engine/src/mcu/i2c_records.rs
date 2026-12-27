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
//! - Each low reads low. The line's released level counts its pull-up resistors, with the rail
//!   at its set voltage, and each chip output's own pull-up on it to its supply, such as the
//!   ATmega328P's that `Wire.begin()` turns on. The low each chip output on the line makes
//!   against that is at most `VOL`, 0.4 V, the low an I2C output
//!   guarantees and every I2C input reads low (NXP UM10204, Rev. 7.0, Table 10). A target reads
//!   the line's released level through its own `SCL` and `SDA` watches, and takes no record
//!   while either reads low, as it would see no edge then.
//! - On an ESP32 and an ESP32-S3, the released level keeps every pin on the line inside its
//!   window, out of its near band. A pin's `rating.voltage` counts how long the line sits past
//!   its ceiling, and a records line sits high through every transfer. An ATmega328P tells
//!   when in each step its lines would be low, which `crate::ratings` takes off that time, so its
//!   bus runs as records past a ceiling too, on a rail whose resistors to ground draw all the
//!   lines push in and that nothing else pushes into. Any other rail climbs between the lows, and
//!   could pass a ceiling itself. The rails must also hold still or step, as [`super::steady_rail`]
//!   says, and keep the line clearly over that ceiling or clearly not over it under any of their
//!   loads, as [`is_clear`] says. A close call stays on its edges, where each low's dip decides it.
//!
//! A line whose pull-ups go to a rail only a regulator feeds is up while the regulator is fed, and
//! that can change in the run, with a switch or a MOSFET in the module's supply. On its edges
//! each low pulls an unfed rail down, but no line moves here, so the pull-ups alone would lift
//! the rail and the module on it. So the build gives the master a form, [`Feed`], that is above 0
//! while the rail its regulator's input can give, as solved now, puts the line over the master's
//! own threshold. An ATmega328P and an ESP32 read the line high only then, and an ATmega328P that
//! waits for `SCL` holds `SDA` as it does on its edges. A target reads its supply as solved, as
//! ever.
//!
//! An ESP32-S3 gets each bus's form as a watch of its own. While it is at or below 0 the port
//! moves that bus's pads, as a bus on its edges does, so its lows load the rail and it reads the
//! line that is left. A transfer that began with a supply does so from its next `SCL` fall. Its
//! last record says where in its byte it is, and a target still up takes the rest on its pins. One
//! that began without stays on the pads up to its STOP. The form reads the regulator's input,
//! since the rail behind it can't tell. No low loads the rail while the bus runs as records, so a
//! capacitor there would never run down. The ESP32-S3 also reads each target's supplies and
//! address pin, since a target that loses its own supply forgets the byte it was in and lets go of
//! `SDA`.
//!
//! A regulator gives current and takes none back, so its rail is fixed only while something draws
//! what the lines push into it. An ATmega328P's own pull-ups to 5 V push into a 3.3 V module's
//! rail, and on the edges each low stops that push and pulls far more back out. So the chip's
//! supply stamps both at the rail, by the share of the time up to the chip's next stop that its
//! bit table and the targets' answer hold each line low. Between transfers the rail rises as it
//! does on the edges. Only a chip whose own supply is fed through a board's fuse and switch, as
//! an Uno's, does this.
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
//! An ATmega328P that lets the lines go inside a transfer ends it with an [`I2cOp::Cut`]. A target
//! that holds `SDA` then holds it on its pad, and the bus runs on its edges until a START finds
//! both lines high.
//!
//! [`I2cOp::Cut`]: orbe_mcu::I2cOp::Cut
//!
//! The master's I2C hardware runs the pins only while it is on: an ATmega328P's TWI while `TWEN`
//! is set, and an ESP32's or an ESP32-S3's port while the GPIO matrix routes its signals out on
//! the pads. Otherwise they are plain pins and move as ever, so [`record_lines`] names a bus only
//! while its hardware runs it.

use std::collections::BTreeMap;

use orbe_espressif::s3::{I2cTargetWatches, I2cWatches};
use orbe_mcu::I2cHold;

use super::Mcu;
use super::steady_rail::{Rails, strongest_pull_up};
use crate::active::i2c::DATA_HOLD_PS;
use crate::active::route::NetLines;
use crate::active::{Chip, Core, I2cTake, Output, Supply};
use crate::mna::Node;
use crate::netlist::{Chip as ChipModel, Model, NetId, Netlist, PartId};
use crate::ratings::Ceiling;
use crate::watch::{Signal, Watch};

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
        let s3 = matches!(chip.core, Core::Mcu(Mcu::Esp32s3(_)));
        let first = chip.watches.len();
        let mut added = Vec::new();
        let mut watches = Vec::new();
        let mut armed = Vec::new();
        let mut gates = Vec::new();
        let mut lows = [None; 2];
        for (scl, sda) in buses {
            let Some(lanes) = bus_qualifies(netlist, &lines, actives, k, [scl, sda]) else {
                continue;
            };
            armed.push((scl, sda));
            lows = [lanes[0].low, lanes[1].low];
            let mut fed = (lanes.iter())
                .filter_map(|lane| lane.feed.as_ref())
                .filter_map(|feed| feed.lifts(chip));
            if !s3 {
                gates.extend(fed);
                continue;
            }
            // An ESP32-S3 reads what it needs of each bus after its own watches.
            let mut add = |watch: Watch| {
                added.push(watch);
                first + added.len() - 1
            };
            let nets = [scl, sda].map(|o| chip.outputs[o].pin);
            watches.push(I2cWatches {
                fed: fed.next().map(|(_, form)| {
                    let gate = Some(fed.map(|(_, form)| form).collect());
                    let form = Watch::comparator(form);
                    add(Watch { gate, ..form })
                }),
                targets: (actives.iter())
                    .filter(|t| (t.takes.i2c).is_some_and(|take| [take.scl, take.sda] == nets))
                    .filter_map(|target| Some((target, target.core.i2c_bus()?)))
                    .map(|(target, bus)| {
                        let mut add = |&watch: &usize| add(target.watches[watch].clone());
                        I2cTargetWatches {
                            address: bus.address,
                            address_high: bus.address_high.as_ref().map(&mut add),
                            power: bus.power.iter().map(add).collect(),
                        }
                    })
                    .collect(),
            });
        }
        if armed.is_empty() {
            continue;
        }
        let chip = &mut actives[k];
        chip.watches.append(&mut added);
        for (watch, signal) in gates {
            (chip.watches[watch].gate.get_or_insert_default()).push(signal);
        }
        match &mut chip.core {
            Core::Mcu(Mcu::Atmega328p(host)) => {
                host.mcu.hold_i2c(HOLD);
                if lows != [None; 2] {
                    host.mcu.mark_i2c_starts();
                    let (vcc, gnd) = (chip.outputs[0].vcc, chip.outputs[0].gnd);
                    let supply = (chip.supply).get_or_insert_with(|| Supply::idle(vcc, gnd));
                    supply.lows = lows;
                }
            }
            Core::Mcu(Mcu::Esp32(host)) => host.mcu.hold_i2c(&armed, HOLD),
            Core::Mcu(Mcu::Esp32s3(host)) => host.mcu.hold_i2c(&armed, HOLD, first, watches),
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

/// What a line of a bus that runs as records does to its pull-ups' rail.
#[derive(Default)]
struct Lane {
    feed: Option<Feed>,
    /// Its output, the rail its lows pull down and by how many siemens, on a chip that draws it,
    /// as [`Supply::lows`] takes it.
    low: Option<(usize, NetId, f64)>,
}

/// What feeds the pull-ups of a line whose rail is a linear regulator's output.
struct Feed {
    line: NetId,
    /// The regulator's input, and volt it drops from there at no load.
    input: NetId,
    drop: f64,
    /// The share of the line's pull-up conductance that goes to the rail. The rest goes to the
    /// master's supply, `vcc`.
    share: f64,
    vcc: NetId,
}

impl Feed {
    /// `chip`'s watch of the line, and a form that is above 0 while the line would rise past the
    /// watch's threshold with its rail at what the regulator's input gives, however high the
    /// pull-ups alone hold it. Its input tells what feeds it. Back through the regulator's own
    /// diode the rail lifts an unfed input too, but only to a diode drop under itself, and
    /// `drop` comes off that again.
    fn lifts(&self, chip: &Chip) -> Option<(usize, Signal)> {
        let line = Node::from(self.line);
        let on = |&(node, _): &(Node, f64)| node == line;
        let k = (chip.watches.iter()).position(|watch| watch.rise.terms.iter().any(on))?;
        let Signal { mut terms, offset } = chip.watches[k].rise.clone();
        let (_, weight) = terms.swap_remove(terms.iter().position(on)?);
        terms.push((Node::from(self.input), weight * self.share));
        terms.push((Node::from(self.vcc), weight * (1.0 - self.share)));
        let offset = offset + weight * self.share * self.drop;
        Some((k, Signal { terms, offset }))
    }
}

/// Ohm, more than any resistor a supply runs through, such as a battery's 1.7 ohm, and less than
/// any pull-up.
const SUPPLY_OHMS: f64 = 100.0;

/// The input of the linear regulator that alone feeds `rail`, and the volt it drops from there at
/// no load. `None` for a rail something else may feed too, such as a Nano's 5 V, which its USB
/// socket feeds past the regulator, since that regulator's input does not tell whether it is up.
fn sole_feed(netlist: &Netlist, actives: &[Chip], rail: NetId) -> Option<(NetId, f64)> {
    let mut outputs = actives.iter().flat_map(|chip| &chip.outputs);
    if outputs.any(|output| output.pin == rail) {
        return None;
    }
    let mut feed = None;
    for (_, part) in netlist.parts() {
        let on = |net: &NetId| *net == rail;
        match &part.model {
            model if !model.pins().iter().any(on) => {}
            Model::LinearRegulator(reg) if reg.pins[1] == rail && feed.is_none() => {
                feed = Some((reg.pins[0], reg.dropout_voltage.si.get()));
            }
            Model::LinearRegulator(reg) if reg.pins[1] != rail => {}
            Model::Capacitor(_) | Model::Chip(_) => {}
            Model::Resistor(r)
                if (r.resistance.fixed()).is_some_and(|r| r.si.get() > SUPPLY_OHMS) => {}
            _ => return None,
        }
    }
    feed
}

/// Whether master `actives[k]`'s bus on its outputs `[scl, sda]` qualifies to run as records.
#[cfg(test)]
pub(crate) fn qualify(
    netlist: &Netlist,
    lines: &NetLines,
    actives: &[Chip],
    k: usize,
    outputs: [usize; 2],
) -> bool {
    bus_qualifies(netlist, lines, actives, k, outputs).is_some()
}

/// What each line of that bus does to its rail, when it qualifies.
fn bus_qualifies(
    netlist: &Netlist,
    lines: &NetLines,
    actives: &[Chip],
    k: usize,
    outputs: [usize; 2],
) -> Option<[Lane; 2]> {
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
    let tells_lows = matches!(chip.core, Core::Mcu(Mcu::Atmega328p(_)));
    let mut lanes = [Lane::default(), Lane::default()];
    // Each line's rail, and ampere the released line pushes into it.
    let mut pushed: Vec<(NetId, f64)> = Vec::new();
    // Each ceiling a line is past or near, with what that line hangs from.
    let mut close: Vec<(Vec<Pull>, Ceiling, NetId)> = Vec::new();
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
        // The line's released level, its Thevenin source, from the resistors to the rail and
        // each output's own pull-up to its chip's supply, such as the ATmega328P's that
        // `Wire.begin()` turns on.
        let to_rail = siemens;
        let mut amps = rail_volts(netlist, lines, rail?)? * siemens;
        // The rails the released line hangs from and the siemens to each: through the resistors and
        // what each output leaks, and through the chips' own pull-ups.
        let mut always = vec![(rail?, siemens)];
        let mut pull_ups = Vec::new();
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
                if let Some(ohms) = strongest_pull_up(output) {
                    pull_ups.push((output.vcc, 1.0 / ohms));
                    amps += rail_volts(netlist, lines, output.vcc)? / ohms;
                    siemens += 1.0 / ohms;
                }
                if let Some(ohms) = output.leakage {
                    always.extend([output.vcc, output.gnd].map(|net| (net, 1.0 / ohms)));
                }
                on.push((output, other.core.weakest(output.low.resistance)));
            }
        }
        if mine != 1 {
            return None;
        }
        let vcc = chip.outputs[outputs[lane]].vcc;
        lanes[lane].feed = sole_feed(netlist, actives, rail?).map(|(input, drop)| Feed {
            line: net,
            input,
            drop,
            share: to_rail / siemens,
            vcc,
        });
        if set_volts(netlist, vcc).is_none() {
            let low = chip.outputs[outputs[lane]].low.resistance;
            lanes[lane].low = Some((outputs[lane], rail?, 1.0 / (1.0 / to_rail + low)));
        }
        let volts = amps / siemens;
        pushed.push((
            rail?,
            (volts - rail_volts(netlist, lines, rail?)?) * to_rail,
        ));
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
            for window in ratings.windows.iter().filter(|window| window.net == net) {
                let Some(above) = window.above else { continue };
                let near = match above {
                    Ceiling::Fixed(limit) => limit * (1.0 - NEAR),
                    Ceiling::OverSupply(margin) => {
                        rail_volts(netlist, lines, ratings.vcc.1)? + margin * (1.0 - NEAR)
                    }
                };
                if volts > near {
                    if !tells_lows {
                        return None;
                    }
                    // The chips' own pull-ups are off until the sketch turns them on, and may go off
                    // again.
                    let pulled = [&always[..], &pull_ups[..]].concat();
                    close.extend([always.clone(), pulled].map(|on| (on, above, ratings.vcc.1)));
                }
            }
        }
    }
    let held = |&(rail, _): &(NetId, f64)| {
        let into: f64 = (pushed.iter().filter(|(on, _)| *on == rail))
            .map(|(_, amps)| amps)
            .sum();
        into <= NO_PUSH
            || drawn(netlist, lines, actives, &nets, rail).is_some_and(|out| out >= into)
    };
    if !close.is_empty() {
        let rails = Rails {
            netlist,
            lines,
            actives,
            bus: nets,
            reset: reset_line(netlist, master),
        };
        let clear = |(pulls, ceiling, vcc): &(Vec<_>, _, _)| {
            is_clear(&rails, pulls, *ceiling, *vcc) == Some(true)
        };
        if !pushed.iter().all(held) || !close.iter().all(clear) {
            return None;
        }
    }
    Some(lanes)
}

/// A net a line hangs from, and the siemens to it.
type Pull = (NetId, f64);

/// Volt, more than what [`Rails::span`] leaves out, such as a regulator's line regulation, 0.24 mV
/// on a Nano's 5 V.
const SLACK: f64 = 1e-3;

/// Whether a released line that hangs from `pulls` is clearly over `ceiling`, which may hang
/// from `vcc`, or clearly not over it, whatever its rails' loads do. `None` when a rail isn't
/// steady.
///
/// A line is over once both numbers are rounded to 3 digits, so between equal and one unit of the
/// last digit apart, 10 mV at 3.6 V, a few tenths of a millivolt decide it. Records can't tell those,
/// since the solution holds no low, and each low dips the rails that hold the line and the ceiling.
/// So the line is clear only at more than one unit over or at none, with each rail anywhere
/// between no load and all its loads and lows at once, as [`Rails::span`] gives it.
fn is_clear(rails: &Rails, pulls: &[Pull], ceiling: Ceiling, vcc: NetId) -> Option<bool> {
    let whole: f64 = pulls.iter().map(|(_, siemens)| siemens).sum();
    // The line over the ceiling is a sum of each rail's voltage by its share.
    let mut shares: BTreeMap<NetId, f64> = BTreeMap::new();
    for &(rail, siemens) in pulls {
        *shares.entry(rail).or_default() += siemens / whole;
    }
    let mut limit = match ceiling {
        Ceiling::Fixed(limit) => limit,
        Ceiling::OverSupply(margin) => {
            *shares.entry(vcc).or_default() -= 1.0;
            margin
        }
    };
    let (mut least, mut most) = (-limit, -limit);
    for (rail, share) in shares {
        let [low, high] = match rail {
            NetId::GROUND => [0.0; 2],
            rail => rails.span(rail)?,
        };
        least += (share * low).min(share * high);
        most += (share * low).max(share * high);
    }
    if matches!(ceiling, Ceiling::OverSupply(_)) {
        limit += rails.span(vcc)?[1];
    }
    let line = limit + most.max(0.0);
    let unit = libm::pow(10.0, libm::floor(libm::log10(line)) - 2.0);
    Some(least > unit + SLACK || most < -SLACK)
}

/// The net of an ATmega328P's `RESET`, `None` while its fuses make that pin a port pin.
fn reset_line(netlist: &Netlist, master: PartId) -> Option<NetId> {
    let model = &netlist.part(master).model;
    let Model::Chip(ChipModel::Atmega328p(mcu)) = model else {
        return None;
    };
    let pin = model.pin_names().iter().position(|&pin| pin == "PC6")?;
    mcu.fuses.has_reset().then_some(model.pins()[pin])
}

/// Ampere, under what any pull-up pushes and over what rounding leaves of two equal voltages.
const NO_PUSH: f64 = 1e-9;

/// Ampere the resistors from fixed rail `rail` to ground draw at its set voltage. `None` when
/// something else than the bus's `lines` may push into the rail, so those resistors alone don't
/// tell. What feeds it, a capacitor to ground, a chip it supplies, and a resistor to a net only
/// chips' inputs read, push nothing.
fn drawn(
    netlist: &Netlist,
    lines: &NetLines,
    actives: &[Chip],
    bus: &[NetId; 2],
    rail: NetId,
) -> Option<f64> {
    let driven = |net| (actives.iter().flat_map(|chip| &chip.outputs)).any(|out| out.pin == net);
    let ends = |pins: &[NetId]| pins.iter().all(|net| [rail, NetId::GROUND].contains(net));
    let read_only = |net: NetId| {
        let quiet = |model: &Model| match model {
            Model::Chip(_) => true,
            Model::Resistor(r) => r.pins.iter().all(|&end| end == net || ends(&[end])),
            _ => false,
        };
        !driven(net)
            && (netlist
                .parts()
                .filter(|(_, part)| part.model.pins().contains(&net)))
            .all(|(_, part)| quiet(&part.model))
    };
    if driven(rail) {
        return None;
    }
    let mut siemens = 0.0;
    for (_, part) in netlist.parts() {
        match &part.model {
            model if !model.pins().contains(&rail) => {}
            Model::Resistor(r) if ends(&r.pins) => siemens += 1.0 / r.resistance.fixed()?.si.get(),
            Model::Resistor(r)
                if (r.pins.iter())
                    .all(|&end| end == rail || bus.contains(&end) || read_only(end)) => {}
            Model::LinearRegulator(reg) if reg.pins[1] == rail => {}
            Model::VoltageSource(source) if ends(&source.pins) => {}
            Model::Capacitor(c) if ends(&c.pins) => {}
            Model::Chip(_) => {}
            _ => return None,
        }
    }
    Some(rail_volts(netlist, lines, rail)? * siemens)
}

/// Volt, the set voltage of fixed rail `net` over ground, a steady voltage source's or a
/// linear regulator's output, or a net such a source feeds through a board's fuse and switch.
/// `None` for any other rail.
pub(super) fn rail_volts(netlist: &Netlist, lines: &NetLines, net: NetId) -> Option<f64> {
    set_volts(netlist, net).or_else(|| lines.fed_volts(net))
}

/// Volt, the set voltage of the steady source or the regulator whose output is `net` itself.
fn set_volts(netlist: &Netlist, net: NetId) -> Option<f64> {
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
