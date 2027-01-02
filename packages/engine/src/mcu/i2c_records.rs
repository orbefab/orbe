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
//!   A target with only one of its pins on the bus may be there too, while pull-ups alone hold its
//!   other line, its ground is the scene's own and its supplies are fixed rails. It hears no START
//!   or no clock, so it takes no record and answers nothing.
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
//!   bus may run as records past a ceiling too.
//! - Where a line is near a ceiling or past it, or its pull-ups go to several rails, the lows
//!   decide nothing, as [`super::extremes`] finds by solving the circuit.
//! - No source that feeds something changes in the run.
//!
//! The solves take a pin that sits straight on a button, a capacitor, a source, a rail or ground
//! for an input. So the bus goes to its edges for good once the sketch drives one.
//!
//! A line whose pull-ups go to a rail only a regulator feeds is up while the regulator is fed, and
//! that can change in the run, with a switch or a MOSFET in the module's supply. On its edges
//! each low pulls an unfed rail down, but no line moves here, so the pull-ups alone would lift
//! the rail and the module on it. So the build gives the master a form, [`Feed`], that is above 0
//! while the rail its regulator's input can give, as solved now, puts the line over the master's
//! own threshold. An ESP32 reads the line high only then. A target reads its supply as solved, as
//! ever.
//!
//! An ATmega328P and an ESP32-S3 get each bus's form as a watch of its own. While it is at or below
//! 0 the master moves that bus's pads, as a bus on its edges does, so its lows load the rail and it
//! reads the line that is left. It does so too for [`AROUND_PS`] before and after each move of a
//! switch that may be in a supply, since the rails take a while to settle and the lows count then.
//! A transfer that began with a supply does so from its next `SCL` fall. Its last record says where
//! in its byte it is, and a target still up takes the rest on its pins. One that began without
//! stays on the pads up to its STOP. The form reads the regulator's input, since the rail behind it
//! can't tell. No low loads the rail while the bus runs as records, so a capacitor there would
//! never run down. The same watch also drops while an upstream linear regulator's live pass
//! current sits close enough to its current limit or rated current that pulling both lines low
//! could cross either, so a bright load that pushes the regulator over its limit runs on the pads
//! while lighter loads keep running as records. Both also read each target's supplies and address
//! pin, since a target that loses its own supply forgets the byte it was in and lets go of `SDA`.
//!
//! A regulator gives current and takes none back, so its rail is fixed only while something draws
//! what the lines push into it. An ATmega328P's own pull-ups to 5 V push into a 3.3 V module's
//! rail, and on the edges each low stops that push and pulls far more back out. So the chip's
//! supply stamps both at the rail, by the share of the time up to the chip's next stop that its
//! bit table and the targets' answer hold each line low. Between transfers the rail rises as it
//! does on the edges. With pull-ups to several rails a [`Low`] stamps this at each of them, and
//! only where [`super::extremes`] finds that the lows move a held reading past its bar, since it
//! takes many more steps. With pull-ups to one rail, only a chip whose own supply is fed through a
//! board's fuse and switch, as an Uno's, does it whatever they move.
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

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use orbe_mcu::{I2cHold, I2cTargetWatches, I2cWatches};
use orbe_model::Time;

use super::Mcu;
use super::extremes::{charges, lows_decide_nothing};
use crate::active::i2c::DATA_HOLD_PS;
use crate::active::route::NetLines;
use crate::active::{Chip, Core, I2cTake, Low, Output, Supply};
use crate::chip::{Active, Kind, kind};
use crate::mna::{Layout, Node};
use crate::netlist::{Model, NetId, Netlist, PartId};
use crate::ratings::{Ceiling, power_pins};
use crate::topology::{feeds_past, firmware_supply, scene_part};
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

/// Share of a regulator's current limit it may carry with both lines low. The clamp takes
/// `chip::regulator::LIMIT_SAG_FRACTION` off its output, where a warning starts, from 99.703%.
const LIMIT_CLEAR: f64 = 0.997;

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
pub(crate) fn hold_i2c(netlist: &Netlist, layout: &Layout, actives: &mut [Chip]) {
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
        let avr = matches!(chip.core, Core::Mcu(Mcu::Atmega328p(_)));
        let first = chip.watches.len();
        let mut added = Vec::new();
        let mut watches = Vec::new();
        let mut armed = Vec::new();
        let mut gates = Vec::new();
        let mut lows = [None, None];
        let mut inputs = Vec::new();
        for (scl, sda) in buses {
            let Some((lanes, taken)) = bus_qualifies(netlist, &lines, actives, k, [scl, sda])
            else {
                continue;
            };
            inputs.extend(taken);
            armed.push((scl, sda));
            lows = [lanes[0].low.clone(), lanes[1].low.clone()];
            let feeds = || lanes.iter().filter_map(|lane| lane.feed.as_ref());
            let lifts = feeds().filter_map(|feed| feed.lifts(chip));
            if !s3 && !avr {
                gates.extend(lifts);
                continue;
            }
            // A source or another regulator can't lose its output to a switch. A sleeping module's
            // rail, lifted by the chip's pull-ups, would pass for a lost supply there.
            let forward = feeds()
                .filter(|feed| set_volts(netlist, feed.input).is_none())
                .map(Feed::forward);
            let mut fed = lifts
                .map(|(_, form)| form)
                .chain(forward)
                .chain(headroom(netlist, layout, &lanes));
            // Those two read whether a bus has a supply after their own watches, and its targets'.
            let mut add = |watch: Watch| {
                added.push(watch);
                first + added.len() - 1
            };
            let nets = [scl, sda].map(|o| chip.outputs[o].pin);
            watches.push(I2cWatches {
                fed: fed.next().map(|form| {
                    let gate = Some(fed.collect());
                    let form = Watch::comparator(form);
                    add(Watch { gate, ..form })
                }),
                targets: (actives.iter())
                    .filter(|t| t.takes.i2c.is_some_and(|take| [take.scl, take.sda] == nets))
                    .filter_map(|target| Some((target, target.core.i2c_bus()?)))
                    .map(|(target, bus)| {
                        let mut add = |&watch: &usize| add(target.watches[watch].clone());
                        I2cTargetWatches {
                            address: bus.address,
                            address_high: (bus.address_high)
                                .map(|(watch, address)| (add(&watch), address)),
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
                let watches = watches.pop().expect("its one bus");
                host.mcu
                    .watch_i2c_supply(watches, &windows(netlist), &inputs);
                if lows != [None, None] {
                    host.mcu.mark_i2c_starts();
                    let (vcc, gnd) = (chip.outputs[0].vcc, chip.outputs[0].gnd);
                    let supply = (chip.supply).get_or_insert_with(|| Supply::idle(vcc, gnd));
                    supply.lows = lows;
                }
            }
            Core::Mcu(Mcu::Esp32(host)) => host.mcu.hold_i2c(&armed, HOLD, &inputs),
            Core::Mcu(Mcu::Esp32s3(host)) => {
                host.mcu
                    .hold_i2c(&armed, HOLD, first, watches, &windows(netlist), &inputs);
            }
            _ => unreachable!("only a master has an I2C bus"),
        }
        chip.sends = true;
    }
}

/// Picoseconds before and after a switch moves that a bus runs on its edges. No transfer of
/// `Wire` at 100 kHz lasts longer, and a module's rail settles in less.
const AROUND_PS: u64 = 5_000_000_000;

/// The time around each move `netlist` has of a switch that may be in a supply.
fn windows(netlist: &Netlist) -> Vec<Range<Time>> {
    let around = |at: Time| {
        let from = at.as_ps().saturating_sub(AROUND_PS);
        Time::from_ps(from)..Time::from_ps(at.as_ps() + AROUND_PS)
    };
    let parts = netlist.parts();
    (parts.flat_map(|(_, part)| moves(&part.model)).map(around)).collect()
}

/// When `model` moves, for a switch that isn't a button to ground.
fn moves(model: &Model) -> Vec<Time> {
    match model {
        Model::Switch(switch) if !switch.pins.contains(&NetId::GROUND) => {
            let events = switch.schedule.events().iter();
            events.map(|event| event.at).collect()
        }
        Model::ChangeoverSwitch(switch) => {
            let events = switch.joined.events().iter();
            events.map(|event| event.at).collect()
        }
        _ => Vec::new(),
    }
}

/// The time from a move of `model` that a person makes at `at` on. Its bounces come after it.
pub(crate) fn moved(model: &Model, at: Time) -> Option<Range<Time>> {
    let last = moves(model).into_iter().max().filter(|&last| last >= at)?;
    Some(at..Time::from_ps(last.as_ps() + AROUND_PS))
}

/// Keeps the I2C bus of `core` on its edges through `window` too, when it runs as records.
/// Returns whether it does. A classic ESP32 can't leave records inside a transfer.
pub(crate) fn keep_on_edges(core: &mut Core, window: &Range<Time>) -> bool {
    match core {
        Core::Mcu(Mcu::Atmega328p(host)) if host.mcu.holds_i2c() => {
            host.mcu.i2c_supply_moves(window);
        }
        Core::Mcu(Mcu::Esp32s3(host)) if !host.mcu.i2c_armed().is_empty() => {
            host.mcu.i2c_supply_moves(window);
        }
        _ => return false,
    }
    true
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
    /// What its lows change, on a chip that draws it, as [`Supply::lows`] takes it.
    low: Option<Low>,
    /// Ampere more each pull-up rail gives when this line goes from released to ground.
    pulls: Vec<(NetId, f64)>,
}

/// A form for each linear regulator that feeds a bus pull-up, directly or through other regulators
/// and parts in the supply such as a switch or a diode, above 0 while its pass current stays far
/// enough below its current limit and rated current that pulling both lines to ground cannot cross
/// either.
fn headroom(netlist: &Netlist, layout: &Layout, lanes: &[Lane; 2]) -> Vec<Signal> {
    let mut on_reg: BTreeMap<PartId, f64> = BTreeMap::new();
    for &(rail, mut amps) in lanes.iter().flat_map(|lane| &lane.pulls) {
        let inflow = feeds_past(netlist, NetId::GROUND, rail);
        // The nearest come first, so each regulator's own ground current adds to those before it.
        for inlet in inflow.into_iter().flat_map(|inflow| inflow.steps) {
            if let Model::LinearRegulator(reg) = &netlist.part(inlet.part).model {
                *on_reg.entry(inlet.part).or_default() += amps;
                amps *= 1.0 + reg.ground_current_ratio.si.get();
            }
        }
    }
    let form = |(id, amps): (PartId, f64)| {
        let Model::LinearRegulator(reg) = &netlist.part(id).model else {
            unreachable!("only a regulator is in the map");
        };
        let rated = (reg.max_current.as_ref()).map_or(f64::INFINITY, |rating| rating.si.get());
        let limit = (LIMIT_CLEAR * reg.current_limit.si.get()).min(rated) - amps;
        Signal {
            terms: vec![(Node::Row(layout.branch_row(id, 0)), -1.0)],
            offset: -limit,
        }
    };
    on_reg.into_iter().map(form).collect()
}

/// What feeds the pull-ups of a line whose rail is a linear regulator's output.
struct Feed {
    line: NetId,
    rail: NetId,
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

    /// A form that is above 0 unless the rail feeds the regulator's input back through its diode, as
    /// a charged capacitor on a module that lost its supply does.
    fn forward(&self) -> Signal {
        Signal {
            terms: vec![(Node::from(self.input), 1.0), (Node::from(self.rail), -1.0)],
            offset: -BACK_V,
        }
    }
}

/// Volt, less than a regulator's reverse diode drops at what an open switch leaks, 0.26 V at 1 nA.
const BACK_V: f64 = 0.15;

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

/// A target by its chip's index, its part, and which of its pins are `SCL` and `SDA`.
type Target = (usize, PartId, [usize; 2]);

/// The targets with one pin on its line of the bus `nets`, `[scl, sda]`, and the other on a line
/// that only pull-ups hold, as when its wire is missing. Without `SDA` it hears no START, and
/// without `SCL` no clock, so it never answers. It loads its line, and drives nothing.
///
/// Its ground is the scene's own and its supplies are fixed rails. Its ratings read the line
/// against those two, and on a records line no low shows. Behind a switch, a diode or a resistor in
/// its ground it rises with the line, and each low is under its ground.
fn deaf(netlist: &Netlist, lines: &NetLines, actives: &[Chip], nets: [NetId; 2]) -> Vec<Target> {
    let powered = |part: PartId| {
        power_pins(&netlist.part(part).model).is_some_and(|power| {
            let mut supplies = power.supplies.iter();
            power.ground == NetId::GROUND
                && supplies.all(|&(_, vcc, gnd)| gnd == NetId::GROUND && lines.fixed(vcc))
        })
    };
    let targets = (actives.iter().enumerate())
        .filter_map(|(j, chip)| Some((j, chip.part?, chip.takes.i2c?)))
        .filter(|(_, part, take)| {
            let own = [take.scl, take.sda];
            let held = |lane: usize| {
                let pull_ups = pull_ups_alone(netlist, lines, actives, own[lane], lane);
                pull_ups.is_some_and(|count| count > 0)
            };
            powered(*part) && (0..2).any(|lane| own[lane] == nets[lane] && held(1 - lane))
        });
    targets
        .map(|(j, part, take)| (j, part, take.pins))
        .collect()
}

/// How many pull-ups to fixed rails hold `net`, when nothing else is on it but targets' `SCL`
/// pins, or their `SDA` pins when `lane` is 1. `None` when something else is.
fn pull_ups_alone(
    netlist: &Netlist,
    lines: &NetLines,
    actives: &[Chip],
    net: NetId,
    lane: usize,
) -> Option<usize> {
    let mut count = 0;
    for (id, part) in netlist.parts() {
        for (pin, _) in (part.model.pins().iter().enumerate()).filter(|&(_, &on)| on == net) {
            if let Model::Resistor(resistor) = &part.model {
                let rail = resistor.pins[1 - pin];
                count += 1;
                (rail != NetId::GROUND && lines.fixed(rail)).then_some(())?;
            } else {
                let mut own = actives.iter().filter(|chip| chip.part == Some(id));
                own.find(|chip| chip.takes.i2c.is_some_and(|take| take.pins[lane] == pin))?;
            }
        }
    }
    (!lines.fixed(net)).then_some(count)
}

/// What keeps an I2C target's line from reaching a board statically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum I2cLineOn {
    Open,
    Ground,
    Supply,
}

/// An I2C target line the wiring alone proves cannot talk to a board.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct OpenI2c {
    pub part: String,
    pub net: NetId,
    pub pin: String,
    pub on: I2cLineOn,
}

/// An I2C target miswiring the run itself proves, or an active bus pin already explained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MiswiredI2c {
    WrongPin(String, String, (String, String), (String, String)),
    Swapped(String, [String; 2]),
    Neither(String, [String; 2], Option<[(String, String); 2]>),
    Explained(String, String),
}

fn spi_selected(netlist: &Netlist, part: PartId, on_board: impl Fn(NetId) -> bool) -> bool {
    matches!(
        &netlist.part(part).model,
        Model::Chip(chip) if matches!(
            kind(chip),
            Kind::Active(Active::Bmp280(d) | Active::Bme280(d))
                if d.chip_select() == NetId::GROUND || on_board(d.chip_select())
        )
    )
}

fn skips(netlist: &Netlist, lines: &NetLines, unmodeled: &BTreeSet<String>) -> Vec<NetId> {
    (netlist.nets())
        .filter(|&(id, name)| !lines.fixed(id) && unmodeled.contains(name.as_str()))
        .map(|(id, _)| id)
        .collect()
}

/// Each part of the scene with an I2C target whose wiring alone keeps it from answering: one line
/// on a firmware chip's signal pin while the other reaches only pull-ups and other targets, or one
/// line off fixed rails and open nets while the other is wired straight to ground or a supply.
pub fn half_wired_i2c(netlist: &Netlist, unmodeled: &BTreeSet<String>) -> BTreeSet<OpenI2c> {
    let lines = NetLines::new(netlist);
    let skip = skips(netlist, &lines, unmodeled);
    let (mut chips, mut masters) = (Vec::new(), Vec::new());
    for (id, part) in netlist.parts() {
        if let Model::Chip(chip) = &part.model {
            if firmware_supply(chip).is_some() {
                masters.extend(
                    part.model
                        .pins()
                        .iter()
                        .copied()
                        .filter(|&p| !lines.fixed(p)),
                );
            } else if let Kind::Active(kind) = kind(chip) {
                chips.push(crate::active::chip(id, kind, false, netlist));
            }
        }
    }
    take_i2c(netlist, &mut chips);
    let on_board = |net: NetId| masters.iter().any(|&pin| lines.same(pin, net));
    let mut open = BTreeSet::new();
    for (part, take) in chips.iter().filter_map(|c| Some((c.part?, c.takes.i2c?))) {
        let own = [take.scl, take.sda];
        if spi_selected(netlist, part, on_board)
            || own.iter().any(|&n| skip.iter().any(|&u| lines.same(u, n)))
        {
            continue;
        }
        for (l, net) in own.into_iter().enumerate() {
            let other = own[1 - l];
            let on = if on_board(other) && pull_ups_alone(netlist, &lines, &chips, net, l).is_some()
            {
                Some(I2cLineOn::Open)
            } else if !masters.is_empty()
                && lines.fixed(net)
                && !lines.fixed(other)
                && pull_ups_alone(netlist, &lines, &chips, other, 1 - l).is_none()
            {
                Some(if net == NetId::GROUND {
                    I2cLineOn::Ground
                } else {
                    I2cLineOn::Supply
                })
            } else {
                None
            };
            if let Some(on) = on {
                let p = netlist.part(part);
                let pin = format!(
                    "#{}.pin.{}",
                    p.name.as_str(),
                    p.model.pin_names()[take.pins[l]]
                );
                open.insert(OpenI2c {
                    part: scene_part(&p.name).into(),
                    net,
                    pin,
                    on,
                });
            }
        }
    }
    open
}

/// Miswired I2C targets found from what the firmware's chips drove.
pub(crate) fn miswired_i2c(
    netlist: &Netlist,
    actives: &[Chip],
    cores: &[Core],
    unmodeled: &BTreeSet<String>,
) -> Vec<MiswiredI2c> {
    let lines = NetLines::new(netlist);
    let skip = skips(netlist, &lines, unmodeled);
    let (mut buses, mut pins) = (Vec::new(), Vec::new());
    let (mut any_ran, mut any_moved) = (false, false);
    for (chip, core) in actives.iter().zip(cores) {
        let (Some(part), Core::Mcu(mcu)) = (chip.part, core) else {
            continue;
        };
        let board = scene_part(&netlist.part(part).name).to_string();
        let history = mcu.i2c_buses();
        let moved = history.contains(&super::I2cBus::Moved);
        any_ran |= history.iter().any(|&b| b != super::I2cBus::Unused);
        any_moved |= moved;
        for bus in history.into_iter().filter(|_| !moved) {
            if let super::I2cBus::One([scl, sda]) = bus {
                let pair = (
                    board.clone(),
                    [chip.outputs[scl].pin, chip.outputs[sda].pin],
                );
                if !buses.contains(&pair) {
                    buses.push(pair);
                }
            }
        }
        pins.extend(
            chip.outputs
                .iter()
                .filter(|o| !lines.fixed(o.pin))
                .map(|o| (board.clone(), o.pin)),
        );
    }
    let board_pin = |net: NetId| pins.iter().find(|(_, p)| lines.same(*p, net));
    let name = |net: NetId| netlist.net_name(net).as_str().to_string();
    let static_open = half_wired_i2c(netlist, unmodeled);
    let mut found = Vec::new();
    for (chip, core) in actives.iter().zip(cores) {
        let (Some(part), Some(take)) = (chip.part, chip.takes.i2c) else {
            continue;
        };
        let own = [take.scl, take.sda];
        if core.i2c_answered()
            || spi_selected(netlist, part, |n| board_pin(n).is_some())
            || own.iter().any(|&n| skip.iter().any(|&u| lines.same(u, n)))
            || buses
                .iter()
                .any(|(_, b)| lines.same(own[0], b[0]) && lines.same(own[1], b[1]))
        {
            continue;
        }
        let top = scene_part(&netlist.part(part).name).to_string();
        let open_lanes: Vec<usize> = (0..2)
            .filter(|&l| static_open.iter().any(|o| o.part == top && o.net == own[l]))
            .collect();
        if !open_lanes.is_empty() {
            for l in open_lanes {
                for (b, bus) in buses
                    .iter()
                    .filter(|(_, b)| lines.same(own[1 - l], b[1 - l]))
                {
                    found.push(MiswiredI2c::Explained(b.clone(), name(bus[l])));
                }
            }
        } else if buses
            .iter()
            .any(|(_, b)| lines.same(own[0], b[1]) && lines.same(own[1], b[0]))
        {
            found.push(MiswiredI2c::Swapped(top, own.map(name)));
        } else if let Some((l, (ab, ap), (eb, ep))) = (0..2).find_map(|l| {
            let (board, bus) = buses
                .iter()
                .find(|(_, b)| lines.same(own[1 - l], b[1 - l]) && !lines.same(own[l], b[l]))?;
            let (b, pin) = board_pin(own[l])?;
            (b == board).then(|| (l, (b.clone(), *pin), (board.clone(), bus[l])))
        }) {
            found.push(MiswiredI2c::WrongPin(
                top,
                name(own[l]),
                (ab, name(ap)),
                (eb, name(ep)),
            ));
        } else if any_ran
            && (0..2).all(|l| pull_ups_alone(netlist, &lines, actives, own[l], l).is_some())
        {
            let ex = match buses.as_slice() {
                [(b, bus)] if !any_moved => {
                    Some([(b.clone(), name(bus[0])), (b.clone(), name(bus[1]))])
                }
                _ => None,
            };
            found.push(MiswiredI2c::Neither(top, own.map(name), ex));
        }
    }
    found
}

/// What each line of that bus does to its rail, when it qualifies, and the master's outputs that
/// end that once the sketch drives one.
fn bus_qualifies(
    netlist: &Netlist,
    lines: &NetLines,
    actives: &[Chip],
    k: usize,
    outputs: [usize; 2],
) -> Option<([Lane; 2], Vec<usize>)> {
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
    // A supply that changes can leave the lines weak for as long as it likes.
    if netlist
        .parts()
        .any(|(_, part)| changes(netlist, &part.model))
    {
        return None;
    }
    // The targets on both lines, by chip index.
    let mut targets: Vec<Target> = (actives.iter().enumerate())
        .filter(|&(j, _)| j != k)
        .filter_map(|(j, other)| Some((j, other.part?, other.takes.i2c?)))
        .filter(|(_, _, take)| [take.scl, take.sda] == nets)
        .map(|(j, part, take)| (j, part, take.pins))
        .collect();
    if targets.is_empty() {
        return None;
    }
    targets.extend(deaf(netlist, lines, actives, nets));
    let tells_lows = matches!(chip.core, Core::Mcu(Mcu::Atmega328p(_)));
    let mut lanes = [Lane::default(), Lane::default()];
    // What the lows do to the rails may decide an answer on a line near a ceiling or past it, and
    // with pull-ups to several rails.
    let mut close = false;
    let mut several = false;
    // Whether the master's own supply comes through a board's fuse and switch.
    let mut fused = false;
    for (lane, &net) in nets.iter().enumerate() {
        // The line holds the net alone, since every resistor on it ends on a fixed rail.
        if lines.line(net) != [net] {
            return None;
        }
        let mut siemens = 0.0;
        let mut amps = 0.0;
        let mut rails: Vec<NetId> = Vec::new();
        let mut to: Vec<(NetId, f64)> = Vec::new();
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
                if !rails.contains(&other) {
                    rails.push(other);
                }
                amps += rail_volts(netlist, lines, other)? / ohms;
                siemens += 1.0 / ohms;
                to.push((other, 1.0 / ohms));
            }
        }
        // The line's released level, its Thevenin source, from the resistors to the rails and
        // each output's own pull-up to its chip's supply, such as the ATmega328P's that
        // `Wire.begin()` turns on.
        let to_rail = siemens;
        let mut on: Vec<(&Output, f64)> = Vec::new();
        let mut own: Vec<(NetId, f64)> = Vec::new();
        // Each output on the line, the master's one pad and the targets' own.
        let mut mine = 0;
        for (j, other) in actives.iter().enumerate() {
            for output in other.outputs.iter().filter(|output| output.pin == net) {
                if j == k {
                    mine += 1;
                } else if !targets.iter().any(|&(t, _, _)| t == j) {
                    return None;
                }
                // Behind a switch or a MOSFET in its ground, a module without it rises to its
                // supply, and then each low is under its ground.
                if output.gnd != NetId::GROUND {
                    return None;
                }
                if let Some(ohms) = strongest_pull_up(output) {
                    amps += rail_volts(netlist, lines, output.vcc)? / ohms;
                    siemens += 1.0 / ohms;
                    own.push((output.vcc, 1.0 / ohms));
                }
                on.push((output, other.core.weakest(output.low.resistance)));
            }
        }
        if mine != 1 {
            return None;
        }
        let vcc = chip.outputs[outputs[lane]].vcc;
        if tells_lows {
            let output = &chip.outputs[outputs[lane]];
            let own = output.pull_up.map(|ohms| (vcc, 1.0 / ohms));
            let low = Low::new(outputs[lane], &to, own, output.low.resistance);
            lanes[lane].low = Some(low);
        }
        fused |= set_volts(netlist, vcc).is_none();
        match rails[..] {
            [] => return None,
            [rail] => {
                lanes[lane].feed = sole_feed(netlist, actives, rail).map(|(input, drop)| Feed {
                    line: net,
                    rail,
                    input,
                    drop,
                    share: to_rail / siemens,
                    vcc,
                });
            }
            // What feeds them all stays on through the run, as `lows_decide_nothing` asks.
            _ => several = true,
        }
        let volts = amps / siemens;
        // A low takes the line from `volts` to ground, so it also ends what a higher pull-up
        // pushed into a rail.
        lanes[lane].pulls = (to.iter().chain(&own))
            .map(|&(rail, siemens)| (rail, volts * siemens))
            .collect();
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
                    close = true;
                }
            }
        }
    }
    let (inputs, moves) = if close || several {
        lows_decide_nothing(netlist, master, nets, several, tells_lows)?
    } else {
        (Vec::new(), false)
    };
    if moves && !tells_lows {
        return None;
    }
    // Drawing them takes the solver many more steps, so a run does only where they show.
    if !moves && (several || !fused) {
        lanes.iter_mut().for_each(|lane| lane.low = None);
    }
    Some((lanes, inputs))
}

/// Whether `model` is a source that feeds something and changes in the run.
fn changes(netlist: &Netlist, model: &Model) -> bool {
    let Model::VoltageSource(source) = model else {
        return false;
    };
    let steps = source.voltage.as_steps();
    steps.is_some_and(|steps| !steps.events().is_empty())
        && source.pins.iter().any(|&net| charges(netlist, net))
}

/// Ohm, the strongest pull-up `output`'s chip holds its pin up with.
pub(super) fn strongest_pull_up(output: &Output) -> Option<f64> {
    [output.pull_up, output.strong_pull_up]
        .into_iter()
        .flatten()
        .reduce(f64::min)
}

/// Volt, the set voltage of fixed rail `net` over ground, a steady voltage source's or a
/// linear regulator's output, or a net such a source feeds through a board's fuse and switch.
/// `None` for any other rail.
fn rail_volts(netlist: &Netlist, lines: &NetLines, net: NetId) -> Option<f64> {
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
