//! Between which voltages the rails of an I2C bus stay, on a board that holds nothing more than
//! I2C displays and sensors.
//!
//! A bus of records doesn't load its rails low by low as its edges do. So past a pin's limit, or
//! with pull-ups on more than one rail, it may run so only where nothing else moves the rails.
//! [`Rails::new`] gives each net of the circuit one [`Role`], and then each part must join two
//! roles that [`Rails::draws`] lists. A net or a part with no place there means edges.
//!
//! - **One supply** feeds the board: an ATmega328P's 5 V from its USB socket through a diode, as on
//!   a Nano, or through a fuse and a switch, as on an Uno, or from `VIN` through a regulator, and
//!   an ESP32-S3's 3.3 V through a regulator. The rails are that net and the output of each
//!   regulator from it or from another rail, such as a display module's own.
//! - **On a rail** are capacitors to ground, an LED behind a resistor, and fixed resistors to
//!   ground, to a line of the bus, or to a pin of a module that a capacitor may hold.
//! - **The chips** are the microcontroller, BMP280s, BME280s, MPU-6050s, SSD1306s, SH1106s and
//!   I2C character LCDs, each with its contrast trimmer, and one pixel.
//! - **The board's own parts** are its power LED, the LED on `D13`, what is on its reset and boot
//!   pins, the USB chip's outputs, and the capacitors of the crystal and of `AREF`.
//!
//! So each current out of a rail is a resistance from it or a chip's own figure, and only the bus
//! pushes into one. A rail sits between its voltage at no load and that at all of them at once.
//!
//! A regulator takes no current back. So where the bus pushes into a rail, a resistor or an LED on
//! it must draw that, and else the rail climbs, as a display's does while the display sleeps.
//! [`Rails::lift`] says how far. Such a rail may hold no capacitor: each low takes it down and its
//! end brings it back up, so it stands as high between the lows as with none.
//!
//! [`limits`] then takes every rating the run would check from the parts themselves, and compares
//! the most and the least each can read with it.

use std::collections::BTreeMap;

use crate::active::route::NetLines;
use crate::active::{Chip, Output};
use crate::chip::LinearRegulator;
use crate::device::bmp280::model::{Bme280Sensor, Bmp280Sensor, Load, Sensor};
use crate::device::mpu6050::model::MEASURING_A;
use crate::netlist::{Chip as ChipModel, Model, NetId, Netlist};
use crate::passive::VoltageSource;
use crate::semiconductor::Junction;

mod limits;

pub(super) use limits::Bus;

/// The share of a supply's or a regulator's current limit its load may reach, with everything on it
/// drawing its most. A regulator holds its line up to a thousandth under the limit.
const LIMIT_SHARE: f64 = 0.9;

/// Volt, how far a rail may climb over the input of its regulator, under where the regulator's own
/// diode conducts and under the 0.3 V its sheet allows.
const REVERSE_VOLTS: f64 = 0.25;

/// Ampere, under what any pull-up pushes and over what rounding leaves of two equal voltages.
const NO_PUSH: f64 = 1e-9;

/// Ohm, the most in series with the supply, such as a 9 V battery's 1.7 ohm.
const SOURCE_OHMS: f64 = 10.0;

/// Ohm, the most between a source and a net `NetLines::fed_volts` says it feeds.
const FUSE_OHMS: f64 = 1.0;

/// Farad on the rails that leave an analog reading after a transfer within 3.5 uV of its edges on a
/// Nano or an Uno. With 10 uF it is 0.3 mV off, and with 100 uF 0.8 mV.
const SETTLED_FARADS: f64 = 2.3e-6;

/// Farad, over a crystal's load capacitor.
const CRYSTAL_FARADS: f64 = 100e-12;

/// What a net is for. Each net has one.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Ground,
    /// The one supply's output, and what it feeds through an Uno's fuse.
    Supply,
    /// The chip's own supply, a Nano's 5 V or a DevKitC's 3.3 V.
    Board,
    /// The output of a regulator from the board's supply or another rail, such as `3V3`.
    Rail,
    /// `SCL` or `SDA`.
    Line,
    Reset,
    /// An ESP32-S3's `GPIO0`, with its button and what holds it up.
    Boot,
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
    /// Only inputs of modules, and resistors and capacitors to ground and resistors to this one
    /// rail.
    Strap(NetId),
    /// The input of a diode or a regulator the board isn't fed through.
    Unfed,
}

/// Why a circuit has no [`Rails`].
pub(super) enum No {
    /// It holds more than the module lists.
    Unlisted,
    /// A supply or a regulator is near its limits.
    Room,
}

/// What the rails of a bus do.
pub(super) struct Rails<'a> {
    board: Board<'a>,
    /// Volt, the least and the most each rail sits at, with all its loads and the lows of the bus at
    /// once and with none.
    spans: BTreeMap<NetId, [f64; 2]>,
    /// Ampere that what is on each rail draws to ground from its most, whatever the chips do.
    grounded: BTreeMap<NetId, f64>,
    /// Each regulator's input and output, one that feeds another before it.
    fed: Vec<[NetId; 2]>,
    /// Ampere at most out of each rail, and out of the supply.
    amps: BTreeMap<NetId, f64>,
    from: f64,
    /// The rails with a capacitor to ground.
    held: Vec<NetId>,
    /// Farad on the chip's own supply and the rails it feeds, all together.
    farads: f64,
    /// The rail of each [`Role::Strap`].
    straps: BTreeMap<NetId, NetId>,
}

/// A net a line hangs from, and the siemens to it.
pub(super) type Pull = (NetId, f64);

/// A circuit whose nets each have a role.
struct Board<'a> {
    netlist: &'a Netlist,
    actives: &'a [Chip],
    master: &'a Chip,
    supply: &'a VoltageSource,
    /// The regulators from the board's supply on, one that feeds another before it.
    regulators: Vec<&'a LinearRegulator>,
    roles: BTreeMap<NetId, Role>,
    /// Volt, the least an output of the USB chip sits over the chip's own supply.
    lowest: f64,
}

/// The most ampere out of a rail, and the ampere of it that flow to ground whatever the chips do.
type Draw = (NetId, f64, f64);

impl<'a> Rails<'a> {
    /// The rails around `bus`, the lines of master `actives[k]`'s I2C bus.
    pub(super) fn new(
        netlist: &'a Netlist,
        lines: &NetLines,
        actives: &'a [Chip],
        k: usize,
        bus: [NetId; 2],
    ) -> Result<Rails<'a>, No> {
        let board = Board::new(netlist, lines, actives, k, bus).ok_or(No::Unlisted)?;
        let main = board.main();
        let supply = steady_volts(board.supply).ok_or(No::Unlisted)?;
        let ohms = series(board.supply);
        // What feeds the board's own supply: its voltage at no load, and what the way there drops.
        let mut ways = (netlist.parts().map(|(_, part)| &part.model)).filter(|model| {
            let joins = |role| (model.pins().iter()).any(|&net| board.role(net) == Some(role));
            joins(Role::Supply) && joins(Role::Board)
        });
        let (Some(way), None) = (ways.next(), ways.next()) else {
            return Err(No::Unlisted);
        };
        let volts = match way {
            Model::LinearRegulator(reg) => most(reg, supply),
            Model::Resistor(_) => lines.fed_volts(main).ok_or(No::Unlisted)?,
            _ => supply,
        };
        let mut rails = BTreeMap::from([(main, volts)]);
        for reg in &board.regulators {
            rails.insert(reg.pins[1], most(reg, rails[&reg.pins[0]]));
        }

        let mut amps: BTreeMap<NetId, f64> = BTreeMap::new();
        let mut grounded: BTreeMap<NetId, f64> = BTreeMap::new();
        for (rail, drawn, ground) in board.draws(&rails).ok_or(No::Unlisted)? {
            *amps.entry(rail).or_default() += drawn;
            *grounded.entry(rail).or_default() += ground;
        }
        let drawn = |amps: &BTreeMap<_, _>, rail| amps.get(&rail).copied().unwrap_or(0.0);
        for reg in board.regulators.iter().rev() {
            let into = takes(reg, drawn(&amps, reg.pins[1])).ok_or(No::Room)?;
            *amps.entry(reg.pins[0]).or_default() += into;
        }
        let all = drawn(&amps, main);
        let (least, from) = match way {
            Model::LinearRegulator(reg) => {
                let from = takes(reg, all).ok_or(No::Room)?;
                (least(reg, all, supply - ohms * from), from)
            }
            Model::Diode(diode) => (supply - ohms * all - diode.drop_at(all), all),
            _ => (supply - (ohms + FUSE_OHMS) * all, all),
        };
        let limit = (board.supply.current_limit.as_ref()).map_or(f64::INFINITY, |a| a.si.get());
        if from > LIMIT_SHARE * limit || ohms > SOURCE_OHMS {
            return Err(No::Room);
        }
        let mut spans = BTreeMap::from([(main, [least, volts])]);
        for reg in &board.regulators {
            let [input, out, _] = reg.pins;
            let least = self::least(reg, drawn(&amps, out), spans[&input][0]);
            spans.insert(out, [least, rails[&out]]);
        }
        let held = (netlist.parts())
            .filter_map(|(_, part)| match &part.model {
                Model::Capacitor(c) => Some(c.pins),
                _ => None,
            })
            .flatten()
            .collect();
        let farads = (netlist.parts())
            .filter_map(|(_, part)| match &part.model {
                Model::Capacitor(c) if c.pins.iter().any(|net| rails.contains_key(net)) => {
                    Some(c.capacitance.si.get())
                }
                _ => None,
            })
            .sum();
        let straps = (board.roles.iter())
            .filter_map(|(&net, &role)| match role {
                Role::Strap(rail) => Some((net, rail)),
                _ => None,
            })
            .collect();
        Ok(Rails {
            spans,
            grounded,
            fed: (board.regulators.iter())
                .map(|reg| [reg.pins[0], reg.pins[1]])
                .collect(),
            amps,
            from,
            held,
            farads,
            straps,
            board,
        })
    }

    /// Whether what a transfer's lows took from the rails is back by the time an ATmega328P samples
    /// an analog voltage against its supply, 12 us after the STOP at the soonest.
    pub(super) fn settles(&self) -> bool {
        self.farads <= SETTLED_FARADS
    }

    /// Volt, the least and the most `net` sits at, a rail, ground, or a pin of a module that
    /// hangs from them.
    pub(super) fn span(&self, net: NetId) -> Option<[f64; 2]> {
        match self.straps.get(&net) {
            _ if net == NetId::GROUND => Some([0.0; 2]),
            Some(&NetId::GROUND) => Some([0.0; 2]),
            Some(rail) => Some([0.0, self.spans.get(rail)?[1]]),
            None => self.spans.get(&net).copied(),
        }
    }

    /// Lifts each rail that nothing holds down to where `lines` take it, each what that line hangs
    /// from. `false` when a rail with a capacitor, or one another regulator hangs from, climbs too,
    /// or a rail climbs into its regulator's input.
    pub(super) fn lift(&mut self, lines: &[Vec<Pull>]) -> bool {
        let feeds = |rail| self.fed.iter().any(|&[input, _]| input == rail);
        let ground = |rail| self.grounded.get(&rail).copied().unwrap_or(0.0);
        let loose: Vec<[NetId; 2]> = (self.fed.iter().copied())
            .filter(|&[_, rail]| ground(rail) == 0.0 && !self.held.contains(&rail) && !feeds(rail))
            .collect();
        let is_loose = |net| loose.iter().any(|&[_, rail]| rail == net);
        // A loose rail climbs until the lines push nothing into it, so it leaves them as they are
        // without it.
        let mut levels = Vec::new();
        for pulls in lines {
            let (mut amps, mut siemens) = (0.0, 0.0);
            for &(net, to) in pulls.iter().filter(|(net, _)| !is_loose(*net)) {
                let Some([_, most]) = self.span(net) else {
                    return false;
                };
                amps += most * to;
                siemens += to;
            }
            if siemens == 0.0 {
                return false;
            }
            levels.push(amps / siemens);
        }
        // What each other rail draws past what the lines push into it, and into the rails it feeds.
        let mut spare = self.grounded.clone();
        for (pulls, level) in lines.iter().zip(&levels) {
            for &(net, to) in pulls.iter().filter(|(net, _)| !is_loose(*net)) {
                if let Some([_, most]) = self.spans.get(&net) {
                    *spare.entry(net).or_default() -= (level - most).max(0.0) * to;
                }
            }
        }
        for &[input, rail] in self.fed.iter().rev().filter(|&&[_, rail]| !is_loose(rail)) {
            let left = spare.get(&rail).copied().unwrap_or(0.0);
            *spare.entry(input).or_default() += left;
        }
        if spare.values().any(|&left| left < -NO_PUSH) {
            return false;
        }
        for [input, rail] in loose {
            let on = |pulls: &&Vec<Pull>| pulls.iter().any(|&(net, _)| net == rail);
            let hung = lines.iter().zip(&levels).filter(|(pulls, _)| on(pulls));
            let top = hung.fold(self.spans[&rail][1], |top, (_, &level)| top.max(level));
            if top - self.spans[&input][0] > REVERSE_VOLTS {
                return false;
            }
            self.spans.entry(rail).and_modify(|span| span[1] = top);
        }
        true
    }
}

/// Ampere that `reg` takes to give `amps`. `None` near its current limit.
fn takes(reg: &LinearRegulator, amps: f64) -> Option<f64> {
    let limit = reg.current_limit.si.get();
    (amps <= LIMIT_SHARE * limit)
        .then(|| amps * (1.0 + reg.ground_current_ratio.si.get()) + reg.quiescent_current.si.get())
}

/// Volt `reg` gives at `amps` from `input`, or what `input` leaves of it.
fn least(reg: &LinearRegulator, amps: f64, input: f64) -> f64 {
    let volts = reg.output_voltage.si.get();
    let set = volts + reg.line_regulation.si.get() * (input - volts).min(0.0);
    let dropout = reg.dropout_voltage.si.get() + reg.dropout_resistance.si.get() * amps;
    (set - reg.output_resistance.si.get() * amps).min(input - dropout)
}

/// Volt `reg` gives at no load from `input`, by its line regulation, or what `input` leaves of it.
fn most(reg: &LinearRegulator, input: f64) -> f64 {
    let volts = reg.output_voltage.si.get();
    let set = volts + reg.line_regulation.si.get() * (input - volts).max(0.0);
    set.min(input - reg.dropout_voltage.si.get())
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
        let has_reset = match model {
            Model::Chip(ChipModel::Atmega328p(mcu)) => mcu.fuses.has_reset(),
            Model::Chip(ChipModel::Esp32s3(_)) => false,
            _ => return None,
        };
        let main = master.outputs[0].vcc;
        let mut named = vec![(NetId::GROUND, Role::Ground), (main, Role::Board)];
        // An ESP32-S3's receiver is the USB chip's own output.
        let sent = |net: NetId| {
            netlist.parts().any(|(_, part)| {
                matches!(&part.model, Model::VoltageSource(source) if source.pins == [net, main])
            })
        };
        for output in master.outputs.iter().filter(|output| !sent(output.pin)) {
            let at = model.pins().iter().position(|&net| net == output.pin)?;
            let role = match model.pin_names()[at] {
                _ if bus.contains(&output.pin) => Role::Line,
                "PC6" if has_reset => Role::Reset,
                "GPIO0" => Role::Boot,
                "PB5" => Role::D13,
                "PD0" => Role::D0,
                _ => Role::Pin,
            };
            named.push((output.pin, role));
        }
        let mut supply = None;
        let mut lowest = 0.0;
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
                    lowest = levels.into_iter().fold(lowest, f64::min);
                    let steady = source.voltage.as_serial().is_none();
                    named.push((source.pins[0], Role::Signal(series(source), steady)));
                }
                _ => {}
            }
        }
        // Each pass finds the regulators that hang from the last one's.
        let mut regulators: Vec<&LinearRegulator> = Vec::new();
        loop {
            let on = |net: NetId| net == main || regulators.iter().any(|reg| reg.pins[1] == net);
            let next: Vec<_> = (netlist.parts())
                .filter_map(|(_, part)| match &part.model {
                    Model::LinearRegulator(reg) if on(reg.pins[0]) && !on(reg.pins[1]) => Some(reg),
                    _ => None,
                })
                .collect();
            if next.is_empty() {
                break;
            }
            named.extend(next.iter().map(|reg| (reg.pins[1], Role::Rail)));
            regulators.extend(next);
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
                "CHIP_PU" => Role::Reset,
                _ => continue,
            };
            roles.entry(net).or_insert(role);
        }
        let mut board = Board {
            netlist,
            actives,
            master,
            supply: supply?,
            regulators,
            roles,
            lowest,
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

    /// The chip's own supply.
    fn main(&self) -> NetId {
        self.master.outputs[0].vcc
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
        let own = &self.netlist.part(self.master.part?).model;
        match on[..] {
            // One that only reads, such as a Nano's `A6`.
            [model] if std::ptr::eq(model, own) => return Some(Role::Pin),
            [Model::Diode(diode)] if diode.pins[0] == net => return Some(Role::Unfed),
            [Model::LinearRegulator(reg)] if reg.pins[0] == net => return Some(Role::Unfed),
            [Model::Led(_), Model::Resistor(_)] | [Model::Resistor(_), Model::Led(_)] => {
                return Some(Role::Led);
            }
            _ => {}
        }
        let chip = on.iter().any(|model| matches!(model, Model::Chip(_)));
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
                Model::Capacitor(c) if chip && c.pins.contains(&NetId::GROUND) => {}
                // An LCD's contrast, between its supply and ground.
                Model::Potentiometer(pot) if pot.pins[1] == net && rail == NetId::GROUND => {
                    let [a, _, b] = pot.pins;
                    rail = if a == NetId::GROUND { b } else { a };
                }
                Model::Chip(chip) if most_drawn(chip).is_some() => {}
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
                    (Supply, Ground) => {}
                    // A pin of the chip itself may pull against it.
                    (Signal(ohms, _), Board) => {
                        if (self.master.outputs.iter()).any(|output| output.pin == nets[0]) {
                            draws.push((main, volts[&main] / ohms, 0.0));
                        }
                    }
                    _ => return None,
                },
                Model::LinearRegulator(_) => match (pair(0, 1)?, self.role(nets[2])?) {
                    ((Supply | Unfed, Board) | (Board | Rail, Rail), Ground) => {}
                    _ => return None,
                },
                Model::Diode(diode) => match pair(0, 1)? {
                    (Supply | Unfed | Reset, Board) => {}
                    // What holds an ESP32-S3's boot pin up, with its button pressed.
                    (Board, Boot) => {
                        let ohms = diode.series_resistance.si.get();
                        draws.push((main, volts[&main] / ohms, 0.0));
                    }
                    _ => return None,
                },
                Model::Led(_) if pair(0, 1)? == (Led, Ground) => {}
                Model::Switch(_) => match pair(0, 1)? {
                    (Reset | Boot, Ground) | (Ground, Reset) => {}
                    _ => return None,
                },
                Model::Capacitor(c) => match (pair(0, 1)?, c.initial.is_none()) {
                    ((Supply | Board | Rail | Aref | Strap(_), Ground), true)
                    | ((Ground, Supply | Board | Rail | Aref | Strap(_)), true)
                    | ((Reset, Ground) | (Ground, Reset), true) => {}
                    ((Crystal, Ground) | (Ground, Crystal), _)
                        if c.capacitance.si.get() <= CRYSTAL_FARADS => {}
                    ((Signal(ohms, true), Reset) | (Reset, Signal(ohms, true)), true) => {
                        draws.push((main, volts[&main] / ohms, 0.0));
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
                        (Board | Rail, Ground) => draws.push((nets[from], rail?, rail?)),
                        (Board | Rail, Line) | (Board, Reset) => {
                            draws.push((nets[from], rail?, 0.0));
                        }
                        (Board | Rail, Strap(to)) if to == nets[from] => {
                            draws.push((nets[from], rail?, 0.0));
                        }
                        // One LED on `D13`, and one power LED on each rail.
                        (D13, Led) if !leds.contains(&nets[from]) => {
                            leds.push(nets[from]);
                            draws.push((main, volts[&main] / ohms, 0.0));
                        }
                        (Board | Rail, Led) if !leds.contains(&nets[from]) => {
                            leds.push(nets[from]);
                            let drop = self.led_on(nets[to])?.drop_at(rail?);
                            let least = (volts[&nets[from]] - drop) / ohms;
                            draws.push((nets[from], rail?, least.max(0.0)));
                        }
                        (Signal(_, false), D0) => {
                            draws.push((main, volts[&main] / ohms, 0.0));
                        }
                        (Ground, Strap(_)) | (Strap(_), Ground) => {}
                        (Supply, Supply) | (Board, Supply) => {}
                        _ => return None,
                    }
                }
                Model::Potentiometer(pot) => {
                    let end = usize::from(nets[0] == NetId::GROUND) * 2;
                    match (pair(end, 2 - end)?, self.role(nets[1])?) {
                        ((Board | Rail, Ground), Strap(rail)) if rail == nets[end] => {
                            let amps = volts[&rail] / pot.resistance.si.get();
                            draws.push((rail, amps, amps));
                        }
                        _ => return None,
                    }
                }
                Model::Chip(_) if Some(id) == self.master.part => {
                    let supply = self.master.supply.iter();
                    let own = supply.flat_map(|supply| supply.conductances.iter());
                    draws.push((main, volts[&main] * own.copied().fold(0.0, f64::max), 0.0));
                    // A low takes what the chip's own pull-up on that pin gives.
                    for output in &self.master.outputs {
                        if let Some(Line | Reset) = self.role(output.pin) {
                            let ohms = strongest_pull_up(output).unwrap_or(f64::INFINITY);
                            draws.push((main, volts[&main] / ohms, 0.0));
                        }
                    }
                }
                Model::Chip(chip) => {
                    let amps = most_drawn(chip)?;
                    let pixel = matches!(chip, ChipModel::Ws2812(_));
                    let fits = |&net: &NetId| match self.role(net) {
                        Some(Board | Rail | Ground | Strap(_)) => true,
                        Some(Line) => !pixel,
                        Some(Pin) => pixel,
                        _ => false,
                    };
                    if !nets.iter().all(fits) {
                        return None;
                    }
                    let (vcc, _) = (self.actives.iter())
                        .find(|chip| chip.part == Some(id))
                        .and_then(|chip| chip.draw)?;
                    // Its supply is a rail, not a strap.
                    volts.get(&vcc)?;
                    draws.push((vcc, amps, 0.0));
                }
                _ => return None,
            }
        }
        Some(draws)
    }

    fn led_on(&self, anode: NetId) -> Option<&Junction> {
        self.netlist
            .parts()
            .find_map(|(_, part)| match &part.model {
                Model::Led(led) if led.pins[0] == anode => Some(led),
                _ => None,
            })
    }
}

/// Ampere, the most a chip a module or a board may hold draws. `None` for any other chip.
fn most_drawn(chip: &ChipModel) -> Option<f64> {
    match chip {
        ChipModel::Bmp280(_) => Some(Bmp280Sensor::amps(Load::Pressure)),
        ChipModel::Bme280(_) => Some(Bme280Sensor::amps(Load::Pressure)),
        ChipModel::Mpu6050(_) => Some(MEASURING_A),
        ChipModel::Ssd1306(oled) | ChipModel::Sh1106(oled) => {
            let draw = oled.draw.as_ref()?;
            let [logic, half, all] = [
                &draw.logic_current,
                &draw.half_lit_current,
                &draw.all_lit_current,
            ]
            .map(|amps| amps.si.get());
            // On the line through half and all of the glass lit, the most is at one end.
            Some(logic + all.max(2.0 * half - all))
        }
        ChipModel::Hd44780I2c(lcd) => {
            let draw = lcd.draw.as_ref()?;
            Some(draw.logic_current.si.get() + draw.backlight_current.si.get())
        }
        ChipModel::Ws2812(chain) if chain.leds == 1 => {
            let draw = chain.draw.as_ref()?;
            Some(draw.idle_current.si.get() + 3.0 * draw.channel_current.si.get())
        }
        _ => None,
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
