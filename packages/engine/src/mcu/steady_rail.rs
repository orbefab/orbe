//! Between which voltages the rails of an ATmega328P's I2C bus stay, on a board that holds nothing
//! more than I2C sensors.
//!
//! A bus of records loads its rails by the share of the time its lines are low, not low by low. So
//! past a pin's limit it may run so only where nothing else moves the rails. [`Rails::new`] gives
//! each net of the circuit one [`Role`], and then each part must join two roles that
//! [`Rails::draws`] lists. A net or a part with no place there means edges.
//!
//! - **One supply** feeds the board's 5 V, from its USB socket through a diode, as on a Nano, or
//!   through a fuse and a switch, as on an Uno, or from `VIN` through a regulator. The rails are
//!   that 5 V and the output of each regulator from it.
//! - **On a rail** are capacitors to ground, and fixed resistors to ground, to a line of the bus or
//!   to a sensor's address pin.
//! - **The chips** are the ATmega328P, and BMP280s and BME280s.
//! - **The board's own parts** are its power LED, the LED on `D13`, what is on `RESET`, the USB
//!   chip's outputs, and the capacitors of the crystal and of `AREF`.
//!
//! So each current out of a rail is a resistance from it or a chip's own figure, and only the bus
//! pushes into one. A rail sits between its voltage at no load and that at all of them at once.

use std::collections::BTreeMap;

use crate::active::route::NetLines;
use crate::active::{Chip, Output};
use crate::chip::LinearRegulator;
use crate::device::bmp280::model::{Bme280Sensor, Bmp280Sensor, Load, Sensor};
use crate::netlist::{Chip as ChipModel, Model, NetId, Netlist};
use crate::passive::VoltageSource;

/// The share of a supply's or a regulator's current limit its load may reach.
const LIMIT_SHARE: f64 = 0.5;

/// Volt, how far a regulator's input stays above where it drops out.
const DROPOUT_MARGIN: f64 = 0.1;

/// Ohm, the most in series with the supply, such as a 9 V battery's 1.7 ohm.
const SOURCE_OHMS: f64 = 10.0;

/// Ohm, the most between a source and a net `NetLines::fed_volts` says it feeds.
const FUSE_OHMS: f64 = 1.0;

/// Farad, over a crystal's load capacitor.
const CRYSTAL_FARADS: f64 = 100e-12;

/// What a net is for. Each net has one.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Ground,
    /// The one supply's output, and what it feeds through an Uno's fuse.
    Supply,
    /// The chip's own supply, the board's 5 V.
    Board,
    /// The output of a regulator from the board's 5 V, such as `3V3`.
    Rail,
    /// `SCL` or `SDA`.
    Line,
    Reset,
    /// `D13`, with the board's LED.
    D13,
    /// `D0`, which the USB chip sends to.
    D0,
    Crystal,
    Aref,
    /// Any other pin of the chip. Nothing may be on it.
    Pin,
    /// An output of the USB chip, and the ohm behind it. `true` when it never moves.
    Signal(f64, bool),
    /// Between an LED and its resistor.
    Led,
    /// Only sensors' inputs, and resistors to ground and to this one rail.
    Strap(NetId),
    /// The input of a diode or a regulator the board isn't fed through.
    Unfed,
}

/// Volt, the least and the most each rail sits at, with all its loads and the lows of the bus at
/// once and with none, and the ampere its resistors to ground draw.
pub(super) struct Rails(BTreeMap<NetId, ([f64; 2], f64)>);

/// A circuit whose nets each have a role.
struct Board<'a> {
    netlist: &'a Netlist,
    actives: &'a [Chip],
    master: &'a Chip,
    supply: &'a VoltageSource,
    roles: BTreeMap<NetId, Role>,
}

/// Ampere out of a rail, and whether it goes through a resistor straight to ground.
type Draw = (NetId, f64, bool);

impl Rails {
    /// The rails around `bus`, the lines of master `actives[k]`'s I2C bus. `None` when the
    /// circuit holds more than the module lists, or a supply or a regulator is near its limits.
    pub(super) fn new(
        netlist: &Netlist,
        lines: &NetLines,
        actives: &[Chip],
        k: usize,
        bus: [NetId; 2],
    ) -> Option<Rails> {
        let board = Board::new(netlist, lines, actives, k, bus)?;
        let main = board.master.outputs[0].vcc;
        let supply = steady_volts(board.supply)?;
        let ohms = series(board.supply);
        // What feeds the board's 5 V: its voltage at no load, and what the way there drops.
        let regulators = || {
            netlist.parts().filter_map(|(_, part)| match &part.model {
                Model::LinearRegulator(reg) => Some(reg),
                _ => None,
            })
        };
        let mut ways = (netlist.parts().map(|(_, part)| &part.model)).filter(|model| {
            let joins = |role| (model.pins().iter()).any(|&net| board.role(net) == Some(role));
            joins(Role::Supply) && joins(Role::Board)
        });
        let (Some(way), None) = (ways.next(), ways.next()) else {
            return None;
        };
        let volts = match way {
            Model::LinearRegulator(reg) => most(reg, supply),
            Model::Resistor(_) => lines.fed_volts(main)?,
            _ => supply,
        };

        let mut rails = BTreeMap::from([(main, volts)]);
        rails.extend(
            (regulators().filter(|reg| reg.pins[0] == main))
                .map(|reg| (reg.pins[1], most(reg, volts))),
        );
        let mut amps: BTreeMap<NetId, [f64; 2]> = BTreeMap::new();
        for (rail, drawn, grounded) in board.draws(&rails)? {
            let [all, ground] = amps.entry(rail).or_default();
            *all += drawn;
            *ground += if grounded { drawn } else { 0.0 };
        }
        let mut spans = BTreeMap::new();
        let mut least_input = 0.0_f64;
        for reg in regulators().filter(|reg| reg.pins[0] == main) {
            let [drawn, grounded] = amps.get(&reg.pins[1]).copied().unwrap_or_default();
            let fed = Fed::by(reg, drawn)?;
            let span = [fed.volts, rails[&reg.pins[1]]];
            spans.insert(reg.pins[1], (span, grounded));
            least_input = least_input.max(fed.least_input);
            amps.entry(main).or_default()[0] += fed.amps;
        }
        let [drawn, grounded] = amps.get(&main).copied().unwrap_or_default();
        let straight = |drop: f64| Fed {
            volts: supply - ohms * drawn - drop,
            amps: drawn,
            least_input: 0.0,
        };
        let fed = match way {
            Model::LinearRegulator(reg) => Fed::by(reg, drawn)?,
            Model::Diode(diode) => straight(diode.drop_at(drawn)),
            _ => straight(FUSE_OHMS * drawn),
        };
        let limit = (board.supply.current_limit.as_ref()).map_or(f64::INFINITY, |a| a.si.get());
        let holds = fed.volts >= least_input
            && supply - ohms * fed.amps >= fed.least_input
            && fed.amps <= LIMIT_SHARE * limit
            && ohms <= SOURCE_OHMS;
        spans.insert(main, ([fed.volts, volts], grounded));
        holds.then_some(Rails(spans))
    }

    /// Volt, the least and the most `rail` sits at.
    pub(super) fn span(&self, rail: NetId) -> Option<[f64; 2]> {
        self.0.get(&rail).map(|&(span, _)| span)
    }

    /// Ampere that the resistors from `rail` to ground draw, whatever the chips do.
    pub(super) fn grounded(&self, rail: NetId) -> f64 {
        self.0.get(&rail).map_or(0.0, |&(_, amps)| amps)
    }
}

/// What a regulator does at a load: volt it gives, ampere it takes, and volt it needs for that.
struct Fed {
    volts: f64,
    amps: f64,
    least_input: f64,
}

impl Fed {
    fn by(reg: &LinearRegulator, amps: f64) -> Option<Fed> {
        let volts = reg.output_voltage.si.get();
        let dropout = reg.dropout_voltage.si.get() + reg.dropout_resistance.si.get() * amps;
        (amps <= LIMIT_SHARE * reg.current_limit.si.get()).then(|| Fed {
            volts: volts - reg.output_resistance.si.get() * amps,
            amps: amps * (1.0 + reg.ground_current_ratio.si.get()) + reg.quiescent_current.si.get(),
            least_input: volts + dropout + DROPOUT_MARGIN,
        })
    }
}

/// Volt `reg` gives at no load from `input`, by its line regulation.
fn most(reg: &LinearRegulator, input: f64) -> f64 {
    let volts = reg.output_voltage.si.get();
    volts + reg.line_regulation.si.get() * (input - volts).max(0.0)
}

impl<'a> Board<'a> {
    /// Gives each net its role. `None` when one would have two, such as a chip's pin on a rail, or
    /// when a net fits none, or there is no supply or a second one.
    fn new(
        netlist: &'a Netlist,
        lines: &NetLines,
        actives: &'a [Chip],
        k: usize,
        bus: [NetId; 2],
    ) -> Option<Board<'a>> {
        let master = &actives[k];
        let model = &netlist.part(master.part?).model;
        let Model::Chip(ChipModel::Atmega328p(mcu)) = model else {
            return None;
        };
        let main = master.outputs[0].vcc;
        let mut named = vec![(NetId::GROUND, Role::Ground), (main, Role::Board)];
        for output in &master.outputs {
            let at = model.pins().iter().position(|&net| net == output.pin)?;
            let role = match model.pin_names()[at] {
                _ if bus.contains(&output.pin) => Role::Line,
                "PC6" if mcu.fuses.has_reset() => Role::Reset,
                "PB5" => Role::D13,
                "PD0" => Role::D0,
                _ => Role::Pin,
            };
            named.push((output.pin, role));
        }
        let mut supply = None;
        for (_, part) in netlist.parts() {
            match &part.model {
                Model::VoltageSource(source) if source.pins[1] == NetId::GROUND => {
                    named.push((source.pins[0], Role::Supply));
                    if supply.replace(source).is_some() {
                        return None;
                    }
                }
                // The USB chip's outputs swing between the board's 5 V and ground.
                Model::VoltageSource(source) if source.pins[1] == main => {
                    let levels = match source.voltage.as_serial() {
                        Some(serial) => [serial.mark(), serial.space()].map(|v| v.si.get()),
                        None => [steady_volts(source)?; 2],
                    };
                    if !levels.iter().all(|volts| (-5.0..=0.0).contains(volts)) {
                        return None;
                    }
                    let steady = source.voltage.as_serial().is_none();
                    named.push((source.pins[0], Role::Signal(series(source), steady)));
                }
                Model::LinearRegulator(reg) if reg.pins[0] == main => {
                    named.push((reg.pins[1], Role::Rail));
                }
                _ => {}
            }
        }
        let mut roles = BTreeMap::new();
        for (net, role) in named {
            if roles.insert(net, role).is_some() {
                return None;
            }
        }
        // These only read, and the crystal's are pins as any other where the fuses say so.
        for (name, &net) in model.pin_names().iter().zip(model.pins()) {
            let role = match *name {
                "PB6" | "PB7" => Role::Crystal,
                "AREF" => Role::Aref,
                _ => continue,
            };
            roles.entry(net).or_insert(role);
        }
        let mut board = Board {
            netlist,
            actives,
            master,
            supply: supply?,
            roles,
        };
        for (net, _) in netlist.nets() {
            if board.role(net).is_none() {
                let role = match lines.fed_volts(net) {
                    Some(_) => Some(Role::Supply),
                    None => board.between(net),
                };
                board.roles.extend(role.map(|role| (net, role)));
            }
        }
        Some(board)
    }

    fn role(&self, net: NetId) -> Option<Role> {
        self.roles.get(&net).copied()
    }

    /// The role of a net by the parts on it alone.
    fn between(&self, net: NetId) -> Option<Role> {
        let on: Vec<&Model> = (self.netlist.parts())
            .map(|(_, part)| &part.model)
            .filter(|model| model.pins().contains(&net))
            .collect();
        match on[..] {
            [Model::Diode(diode)] if diode.pins[0] == net => return Some(Role::Unfed),
            [Model::LinearRegulator(reg)] if reg.pins[0] == net => return Some(Role::Unfed),
            [Model::Led(_), Model::Resistor(_)] | [Model::Resistor(_), Model::Led(_)] => {
                return Some(Role::Led);
            }
            _ => {}
        }
        let mut rail = NetId::GROUND;
        for model in on {
            match model {
                Model::Resistor(r) => {
                    let end = r.pins[usize::from(r.pins[0] == net)];
                    if end != NetId::GROUND && rail != NetId::GROUND && end != rail {
                        return None;
                    }
                    rail = if end == NetId::GROUND { rail } else { end };
                }
                Model::Chip(ChipModel::Bmp280(_) | ChipModel::Bme280(_)) => {}
                _ => return None,
            }
        }
        Some(Role::Strap(rail))
    }

    /// The most each part draws from the rails, at `volts` of each. `None` when a part isn't one
    /// of these. A part between two nets is told by their roles, in either order.
    fn draws(&self, volts: &BTreeMap<NetId, f64>) -> Option<Vec<Draw>> {
        use Role::*;
        let main = self.master.outputs[0].vcc;
        let mut draws = Vec::new();
        let mut leds = Vec::new();
        for (id, part) in self.netlist.parts() {
            let nets = part.model.pins();
            let pair = |a: usize, b: usize| Some((self.role(nets[a])?, self.role(nets[b])?));
            match &part.model {
                Model::VoltageSource(_) => match pair(0, 1)? {
                    (Supply, Ground) | (Signal(..), Board) => {}
                    _ => return None,
                },
                Model::LinearRegulator(_) => match (pair(0, 1)?, self.role(nets[2])?) {
                    ((Supply | Unfed, Board) | (Board, Rail), Ground) => {}
                    _ => return None,
                },
                Model::Diode(_) => match pair(0, 1)? {
                    (Supply | Unfed | Reset, Board) => {}
                    _ => return None,
                },
                Model::Led(_) if pair(0, 1)? == (Led, Ground) => {}
                Model::Switch(_) => match pair(0, 1)? {
                    (Reset, Ground) | (Ground, Reset) => {}
                    _ => return None,
                },
                Model::Capacitor(c) => match (pair(0, 1)?, c.initial.is_none()) {
                    ((Board | Rail | Aref, Ground) | (Ground, Board | Rail | Aref), true) => {}
                    ((Crystal, Ground) | (Ground, Crystal), _)
                        if c.capacitance.si.get() <= CRYSTAL_FARADS => {}
                    ((Signal(ohms, true), Reset) | (Reset, Signal(ohms, true)), true) => {
                        draws.push((main, volts[&main] / ohms, false));
                    }
                    _ => return None,
                },
                Model::Resistor(r) => {
                    let ohms = r.resistance.fixed()?.si.get();
                    // From a rail first, or from the pin that draws from the board's.
                    let (from, to) = match pair(0, 1)? {
                        (Board | Rail | D13 | Signal(..), _) => (0, 1),
                        _ => (1, 0),
                    };
                    let rail = volts.get(&nets[from]).map(|volts| volts / ohms);
                    match pair(from, to)? {
                        (Board | Rail, Ground) => draws.push((nets[from], rail?, true)),
                        (Board | Rail, Line) | (Board, Reset) => {
                            draws.push((nets[from], rail?, false));
                        }
                        (Board | Rail, Strap(to)) if to == nets[from] => {
                            draws.push((nets[from], rail?, false));
                        }
                        // One power LED, and one on `D13`.
                        (Board | D13, Led) if !leds.contains(&nets[from]) => {
                            leds.push(nets[from]);
                            draws.push((main, volts[&main] / ohms, false));
                        }
                        (Signal(_, false), D0) => {
                            draws.push((main, volts[&main] / ohms, false));
                        }
                        (Ground, Strap(_)) | (Strap(_), Ground) => {}
                        (Supply, Supply) | (Board, Supply) => {}
                        _ => return None,
                    }
                }
                Model::Chip(_) if Some(id) == self.master.part => {
                    let supply = self.master.supply.iter();
                    let own = supply.flat_map(|supply| supply.conductances.iter());
                    draws.push((main, volts[&main] * own.copied().fold(0.0, f64::max), false));
                    // A low takes what the chip's own pull-up on that pin gives.
                    for output in &self.master.outputs {
                        if let Some(Line | Reset) = self.role(output.pin) {
                            let ohms = strongest_pull_up(output).unwrap_or(f64::INFINITY);
                            draws.push((main, volts[&main] / ohms, false));
                        }
                    }
                }
                Model::Chip(ChipModel::Bmp280(_) | ChipModel::Bme280(_)) => {
                    let fits = |&net: &NetId| {
                        matches!(
                            self.role(net),
                            Some(Board | Rail | Ground | Line | Strap(_))
                        )
                    };
                    if !nets.iter().all(fits) {
                        return None;
                    }
                    let (vcc, _) = (self.actives.iter())
                        .find(|chip| chip.part == Some(id))
                        .and_then(|chip| chip.draw)?;
                    // Its supply is a rail, not a strap.
                    volts.get(&vcc)?;
                    let amps = match part.model {
                        Model::Chip(ChipModel::Bmp280(_)) => Bmp280Sensor::amps(Load::Pressure),
                        _ => Bme280Sensor::amps(Load::Pressure),
                    };
                    draws.push((vcc, amps, false));
                }
                _ => return None,
            }
        }
        Some(draws)
    }
}

/// Ohm, the strongest pull-up `output`'s chip holds its pin up with.
pub(super) fn strongest_pull_up(output: &Output) -> Option<f64> {
    [output.pull_up, output.strong_pull_up]
        .into_iter()
        .flatten()
        .reduce(f64::min)
}

/// Ohm, what `source` holds in series.
fn series(source: &VoltageSource) -> f64 {
    (source.series_resistance.as_ref()).map_or(0.0, |ohms| ohms.si.get())
}

/// Volt, what `source` gives. `None` when it changes in the run.
fn steady_volts(source: &VoltageSource) -> Option<f64> {
    let steps = source.voltage.as_steps()?;
    (steps.events().is_empty()).then(|| steps.initial().si.get())
}
