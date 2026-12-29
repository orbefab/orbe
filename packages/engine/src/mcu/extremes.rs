//! Whether the lows of an I2C bus can decide an answer.
//!
//! A bus of records moves no line, so the solved circuit has none of what its lows take from the
//! rails. Where its pull-ups go to several rails, or a line sits near a limit, that may be what a
//! warning or a level hangs on. So the build solves the circuit itself at the ends of what the
//! run can do to its rails: each chip at its least and its most, and each line high and low. The
//! run's own rating checks judge each solve. The lows decide nothing when all of them tell the
//! same with [`MARGIN`] to spare, and none of them shows a current or a power over its limit, since
//! how much it is over says when it warns.
//!
//! That holds only for parts whose currents go one way with the voltages on them, and that stay
//! as they are while the bus runs. [`farads`] lists those, each with all its fields. A new kind or
//! field compiles only once it is there.

use std::collections::BTreeSet;

use orbe_model::Drive;

use super::i2c_records::strongest_pull_up;
use crate::active::{Actives, Core, Output};
use crate::chip::LinearRegulator;
use crate::device::bmp280::model::{Bme280Sensor, Bmp280Sensor, Load, Sensor};
use crate::device::mpu6050::model::MEASURING_A;
use crate::element;
use crate::finite::Finite;
use crate::mna::{Node, Solution, Solver, Stamp, System};
use crate::name::{Name, Quantity, Ref};
use crate::netlist::{Chip as ChipModel, Contact, Model, NetId, Netlist, PartId};
use crate::newton::{Circuit, Conditions, Extra, Iterate, Side};
use crate::observe::{self, Columns};
use crate::op::{self, OP_BUDGET, Settled};
use crate::passive::{Capacitor, Potentiometer, Resistor, Switch, VoltageSource};
use crate::ratings::{PinCurrent, PinRatings, Ratings, Timing};
use crate::semiconductor::Junction;
use crate::topology::scene_part;
use crate::watch::{Signal, Undriven};

/// Farad on the rails that leave an analog reading after a transfer within 3.5 uV of its edges on a
/// Nano or an Uno, whose supply is what they measure against. With 10 uF it is 0.3 mV off, and with
/// 100 uF 0.8 mV.
const SETTLED_FARADS: f64 = 2.3e-6;

/// Ohm. A capacitor behind this much takes and gives too little to move a rail.
const APART_OHMS: f64 = 1000.0;

/// How far past its ends in the solves a reading may be, as a share of how far the loads take it
/// from one end to the other. A solve is as exact as the run. What it can miss is a load, and every
/// load moves a reading by its own share of that way: a chip that draws past its sheet's typical
/// most, a serial line that sends, and a group that draws a little more or less through a rail
/// another one pulls down. The lows are in the solves as they are, so they add nothing.
const MARGIN: f64 = 0.1;

/// Codes whose warnings start when a current or a power has been over for long enough.
const HEATS: [&str; 3] = ["rating.current", "rating.power", "regulator.current_limit"];

/// The share a change may move a held reading by, as `docs/engine/bars.md` sets it. A voltage or a
/// current under the first of its pair may move by the second.
const READING_BAR: f64 = 0.01;
const SMALL_V: [f64; 2] = [10e-3, 0.1e-3];
const SMALL_A: [f64; 2] = [10e-6, 1e-6];

/// Whether whole bytes on `lines`, the bus of `master`, tell what its edges would in `netlist`.
/// `several` says that its pull-ups go to several rails, and `measures` that `master` reads analog
/// voltages against the supply the lows load. `None` when they may not. Otherwise the outputs of
/// `master` that the solves take for inputs, as [`groups`] says, so the bus goes to its edges once
/// the sketch drives one, and whether the lows move a held reading past its bar, so that a run
/// without them reads it wrong.
pub(super) fn lows_decide_nothing(
    netlist: &Netlist,
    master: PartId,
    lines: [NetId; 2],
    several: bool,
    measures: bool,
    regulators: &[Held],
) -> Option<(Vec<usize>, bool, Vec<Signal>)> {
    let farads = farads(netlist, master, several)?;
    if measures && farads > SETTLED_FARADS {
        return None;
    }
    let (mut extremes, inputs) = Extremes::new(netlist, master, lines, measures)?;
    // As few regulators as will do, since the bus runs on its edges while one of them is off.
    let none = std::iter::once(Vec::new());
    let one = regulators.iter().map(|held| vec![held.clone()]);
    let all = (!regulators.is_empty()).then(|| regulators.to_vec());
    for held in none.chain(one).chain(all) {
        extremes.holding = held;
        extremes.tops = vec![f64::MIN; extremes.rails.len()];
        if let Some(moves) = extremes.tell_the_same() {
            return Some((inputs, moves, extremes.forms(regulators)));
        }
    }
    None
}

/// Ampere, the least a regulator gives that counts as holding its rail. It keeps the rail 16 uV or
/// more under where the regulator lets go, several times what a solve resolves.
const HOLDS_A: f64 = 50e-6;

/// Siemens. A load this stiff leaves a rail up to 0.1 mV over where its regulator holds it, so it
/// draws a little less than the least the bus may run as records with. A solve is good to a few
/// microvolts, so its current is good to a few microampere.
const CLAMP: f64 = 1.0;

/// A linear regulator that holds a rail while it gives [`HOLDS_A`] or more. A rail that is held
/// forgets a low within a few times its resistance times the capacitors on it, a microsecond or so.
/// One whose regulator is off keeps what each low took for milliseconds.
#[derive(Clone, Debug)]
pub(super) struct Held {
    rail: NetId,
    /// Above 0 while the regulator holds the rail.
    pub(super) form: Signal,
}

impl Held {
    /// `None` for one whose ground is not the circuit's.
    pub(super) fn new(reg: &LinearRegulator) -> Option<Held> {
        let [input, rail, gnd] = reg.pins;
        let (volts, share) = (reg.output_voltage.si.get(), reg.line_regulation.si.get());
        let drop = HOLDS_A * reg.output_resistance.si.get();
        (gnd == NetId::GROUND).then(|| Held {
            rail,
            form: Signal {
                terms: vec![(Node::from(input), share), (Node::from(rail), -1.0)],
                offset: drop - volts * (1.0 - share),
            },
        })
    }
}

/// Farad of every capacitor a rail charges, a supply's own input too. With pull-ups to one rail,
/// `several` is false and one on a regulator's output doesn't count. `None` when `netlist` holds a
/// part that isn't one of these: a switch other than a contact to ground, a source that changes, a
/// transistor, a coil, a sensing element, or a chip [`most_drawn`] doesn't know.
fn farads(netlist: &Netlist, master: PartId, several: bool) -> Option<f64> {
    let mut farads = 0.0;
    for (id, part) in netlist.parts() {
        match &part.model {
            Model::Resistor(Resistor {
                pins: _,
                resistance,
                max_power: _,
                operating: _,
                max_voltage: _,
            }) => {
                resistance.fixed()?;
            }
            Model::Capacitor(Capacitor {
                pins,
                capacitance,
                initial: _,
                reverse_voltage: _,
                series_resistance: _,
            }) => {
                let feeds = |net: NetId| {
                    on(netlist, net).any(|(_, model)| {
                        matches!(model, Model::LinearRegulator(reg) if reg.pins[1] == net)
                    })
                };
                let counts = |net: NetId| charges(netlist, net) && (several || !feeds(net));
                if pins.iter().any(|&net| counts(net)) {
                    farads += capacitance.si.get();
                }
            }
            Model::VoltageSource(VoltageSource {
                pins: _,
                voltage,
                series_resistance,
                current_limit: _,
                limit_capacitance: _,
                output_capacitor,
                max_current: _,
            }) => {
                // A USB chip's output idles, or sends what the firmware reads.
                let steady = (voltage.as_steps()).is_some_and(|steps| steps.events().is_empty());
                if !steady && voltage.as_serial().is_none() {
                    return None;
                }
                // One across a source with nothing in series stays at its voltage.
                if let (Some(c), Some(_)) = (output_capacitor, series_resistance) {
                    farads += c.capacitance.si.get();
                }
            }
            Model::Diode(junction) | Model::Led(junction) => {
                let Junction {
                    pins: _,
                    saturation_current: _,
                    emission_coefficient: _,
                    series_resistance: _,
                    max_current: _,
                    max_power: _,
                    reverse_voltage: _,
                    law: _,
                } = junction;
            }
            Model::LinearRegulator(LinearRegulator {
                pins: _,
                output_voltage: _,
                line_regulation: _,
                output_resistance: _,
                dropout_voltage: _,
                dropout_resistance: _,
                current_limit: _,
                quiescent_current: _,
                ground_current_ratio: _,
                reverse_diode: _,
                max_current: _,
                max_power: _,
                max_input: _,
                reverse_voltage: _,
                operating_input: _,
            }) => {}
            Model::Switch(Switch {
                pins,
                on_resistance: _,
                off_resistance: _,
                events: _,
                closed: _,
                bounce: _,
                schedule: _,
                max_current: _,
                max_voltage: _,
            }) => {
                if !pins.contains(&NetId::GROUND) {
                    return None;
                }
            }
            Model::Potentiometer(Potentiometer {
                pins,
                resistance: _,
                position: _,
                span,
                max_voltage: _,
            }) => {
                // A sensing element under a fixed feed draws by where it stands.
                if span.is_some() {
                    return None;
                }
                // Its ends draw the same wherever it stands when only chips read its wiper.
                let reads = |model: &Model| matches!(model, Model::Chip(_));
                let mut others = on(netlist, pins[1]).filter(|&(other, _)| other != id);
                if !others.all(|(_, model)| reads(model)) {
                    return None;
                }
            }
            Model::Chip(chip) => {
                if id != master {
                    most_drawn(chip)?;
                }
            }
            Model::CurrentSource(_)
            | Model::Inductor(_)
            | Model::Zener(_)
            | Model::Npn(_)
            | Model::Pnp(_)
            | Model::Nmos(_)
            | Model::Pmos(_)
            | Model::Relay(_)
            | Model::ChangeoverSwitch(_)
            | Model::OpAmp(_)
            | Model::AnalogTempSensor(_)
            | Model::DcMotor(_) => return None,
        }
    }
    Some(farads)
}

/// The parts on `net`.
fn on(netlist: &Netlist, net: NetId) -> impl Iterator<Item = (PartId, &Model)> {
    (netlist.parts())
        .map(|(id, part)| (id, &part.model))
        .filter(move |(_, model)| model.pins().contains(&net))
}

/// Whether something but large resistors, chips and other capacitors is on `net`.
pub(super) fn charges(netlist: &Netlist, net: NetId) -> bool {
    net != NetId::GROUND
        && on(netlist, net).any(|(_, model)| match model {
            Model::Resistor(r) => r.resistance.fixed().is_none_or(|r| r.si.get() < APART_OHMS),
            Model::Capacitor(_) | Model::Chip(_) | Model::Switch(_) => false,
            _ => true,
        })
}

/// Ampere, the most `chip` draws. `None` for one that a bus with several rails may not have beside
/// it, since nothing here says what it does to them.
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
        ChipModel::Ws2812(chain) => {
            let draw = chain.draw.as_ref()?;
            let each = draw.idle_current.si.get() + 3.0 * draw.channel_current.si.get();
            Some(f64::from(chain.leds) * each)
        }
        ChipModel::Ne555(_)
        | ChipModel::Atmega328p(_)
        | ChipModel::SpiReplay(_)
        | ChipModel::St7789(_)
        | ChipModel::Ili9341(_)
        | ChipModel::Gc9a01(_)
        | ChipModel::St77916(_)
        | ChipModel::SdCard(_)
        | ChipModel::Hd44780(_)
        | ChipModel::Cst816(_)
        | ChipModel::Dht22(_)
        | ChipModel::Ds18b20(_)
        | ChipModel::HcSr501(_)
        | ChipModel::Esp32(_)
        | ChipModel::Esp32s3(_)
        | ChipModel::PulsesReplay(_)
        | ChipModel::Hc595(_)
        | ChipModel::Ahct125(_)
        | ChipModel::Max7219(_)
        | ChipModel::Sg90(_)
        | ChipModel::QuadratureEncoder(_)
        | ChipModel::DetentKnob(_)
        | ChipModel::HcSr04(_) => None,
        #[cfg(any(test, feature = "test-live"))]
        ChipModel::TestLive(_) => None,
    }
}

/// Two nets, and what loads them past what the circuit has at power-on, at least and at most, in
/// siemens and ampere.
type Drawn = ([NetId; 2], [[f64; 2]; 2]);

/// The most states of one [`Group`] the build solves.
const MOST_STATES: usize = 64;

/// What one part or pin of a group does: a stage of a pin, a pull-up, a contact or an empty
/// capacitor, or nothing. With the output of the master's pin whose stage it is.
type Put = (Extra, Option<usize>);

/// Nets that meet off the rails, with the parts on them other than chips.
struct Group {
    parts: BTreeSet<PartId>,
    /// Each state the sketch and the user can bring them in.
    states: Vec<Vec<Put>>,
    /// Ampere it draws from each of [`Extremes::rails`] in each state, with every other group in its
    /// first one, so with the rails at their highest, where it draws the most.
    draws: Vec<Vec<f64>>,
}

/// What a solve tells: each warning with what it is about, and each level a chip reads.
type Told = (BTreeSet<(&'static str, Ref)>, Vec<bool>);

/// The circuit, and the solves that stand for every state it can be in.
///
/// A net off the rails feels only its own [`Group`] and the rails. So a round takes one state of
/// every group at once, and there are as many rounds as the largest group has states. A rail feels
/// a group only by the current it draws. So each round draws from each rail what all the groups
/// together draw at the least and at the most, whatever states they are in. In parts whose currents
/// go one way, every voltage and current lies between its values at those ends for any combination
/// of states. Only the heat of a regulator may peak between them, so [`Extremes::same_in`] bounds
/// that by the most it drops and the most it gives.
struct Extremes {
    circuit: Circuit,
    columns: Columns,
    ratings: Ratings,
    master: usize,
    lines: [NetId; 2],
    /// The pins on each line, and the watches that read it.
    own: [(BTreeSet<Ref>, Vec<usize>); 2],
    rated: Option<PinRatings>,
    drawn: Vec<Drawn>,
    rails: Vec<NetId>,
    /// The column of each reading a run holds, and its [`SMALL_V`] or [`SMALL_A`]: the voltage of a
    /// net off the lines that isn't inside a module, and the current of one of the scene's own
    /// parts. The lines' own parts follow each bit, and so does what a source or a regulator gives,
    /// so those are never steady and a run doesn't hold them.
    held: Vec<(usize, [f64; 2])>,
    groups: Vec<Group>,
    /// The regulators that hold their rails whenever the bus runs as records.
    holding: Vec<Held>,
    /// The highest each of [`Self::rails`] is in the solves with both lines high.
    tops: Vec<f64>,
}

impl Extremes {
    /// What is above 0 while the solves stand for the circuit: each of [`Self::holding`] holds its
    /// rail, and every other rail of `regulators` is no higher than they have it. A rail that is not
    /// held keeps for milliseconds what lifted it before.
    fn forms(&self, regulators: &[Held]) -> Vec<Signal> {
        if self.holding.is_empty() {
            return Vec::new();
        }
        let holds = |rail| self.holding.iter().any(|held| held.rail == rail);
        let others = regulators.iter().filter(|other| !holds(other.rail));
        let under = others.map(|other| {
            let top = self.rails.iter().position(|&rail| rail == other.rail);
            Signal {
                terms: vec![(Node::from(other.rail), -1.0)],
                offset: -self.tops[top.expect("a regulator's output is a rail")],
            }
        });
        let held = self.holding.iter().map(|held| held.form.clone());
        held.chain(under).collect()
    }

    /// `None` when a group is not one the solves can stand for, as [`groups`] says, when the
    /// master's pins together may pass more than its supply pins may, or when a solve fails.
    fn new(
        netlist: &Netlist,
        master: PartId,
        lines: [NetId; 2],
        measures: bool,
    ) -> Option<(Extremes, Vec<usize>)> {
        let circuit = Circuit::on_edges(netlist.clone()).ok()?;
        let columns = Columns::new(netlist);
        let gates = circuit.gate_states();
        let ratings = Ratings::new(netlist, &circuit.actives, gates, &columns, Timing::Point);
        let mut drawn: Vec<Drawn> = Vec::new();
        for chip in &circuit.actives {
            if let Some(supply) = &chip.supply {
                let all = || supply.conductances.iter().copied();
                let now = supply.conductances[usize::from(chip.core.load())];
                let [least, most] = [all().reduce(f64::min)?, all().reduce(f64::max)?];
                let more = [[least - now, 0.0], [most - now, 0.0]];
                draw(&mut drawn, [supply.vcc, supply.gnd], more);
            }
            if let (Some((vcc, gnd)), Some(id)) = (chip.draw, chip.part)
                && let Model::Chip(model) = &netlist.part(id).model
            {
                let most = most_drawn(model)?;
                draw(&mut drawn, [vcc, gnd], [[0.0, 0.0], [0.0, most]]);
            }
        }
        let own = lines.map(|line| {
            let pins = netlist.parts().flat_map(|(_, part)| {
                let pins = part.model.pin_names().iter().zip(part.model.pins());
                pins.filter(|&(_, &net)| net == line).map(|(pin, _)| {
                    Ref::Pin(part.name.clone(), Name::new(pin).expect("a pin name"))
                })
            });
            let reads = |&(_, watch): &(usize, &crate::watch::Watch)| {
                (watch.rise.terms.iter()).any(|&(node, _)| node == Node::from(line))
            };
            let watches = circuit.actives.iter().flat_map(|chip| &chip.watches);
            let reads = watches.enumerate().filter(reads).map(|(k, _)| k).collect();
            (pins.collect(), reads)
        });
        let slot = (circuit.actives.iter()).position(|chip| chip.part == Some(master))?;
        let mut rails: BTreeSet<NetId> = drawn.iter().flat_map(|&(nets, _)| nets).collect();
        for (_, part) in netlist.parts() {
            match &part.model {
                Model::LinearRegulator(reg) => rails.extend(reg.pins),
                Model::VoltageSource(source) if source.voltage.as_serial().is_none() => {
                    rails.extend(source.pins);
                }
                _ => {}
            }
        }
        rails.remove(&NetId::GROUND);
        let Model::Chip(chip) = &netlist.part(master).model else {
            return None;
        };
        let nets = netlist.nets().map(|(net, _)| net);
        let nets = nets.filter(|net| !lines.contains(net) && !netlist.is_inside(*net));
        let mut held: Vec<_> = nets.map(|net| (columns.net(net), SMALL_V)).collect();
        for (_, part) in netlist.parts() {
            let gives = matches!(
                part.model,
                Model::VoltageSource(_) | Model::LinearRegulator(_)
            );
            let on_a_line = part.model.pins().iter().any(|net| lines.contains(net));
            if gives || on_a_line || scene_part(&part.name) != part.name.as_str() {
                continue;
            }
            let of = |&quantity: &Quantity| {
                let of = Ref::Quantity(part.name.clone(), quantity);
                quantity.is_current().then(|| columns.index(&of))?
            };
            let currents = part.model.quantities().iter().filter_map(of);
            held.extend(currents.map(|column| (column, SMALL_A)));
        }
        let (groups, inputs) = groups(&circuit, slot, lines, &rails, measures)?;
        let mut extremes = Extremes {
            columns,
            ratings,
            master: slot,
            lines,
            own,
            rated: crate::chip::pin_ratings(chip),
            drawn,
            groups,
            holding: Vec::new(),
            tops: Vec::new(),
            rails: rails.into_iter().collect(),
            held,
            circuit,
        };
        extremes.measure()?;
        Some((extremes, inputs))
    }

    fn rounds(&self) -> usize {
        let states = self.groups.iter().map(|group| group.states.len());
        states.max().unwrap_or(1)
    }

    /// What the parts and pins of each group do in round `round`.
    fn states(&self, round: usize) -> impl Iterator<Item = &[Put]> {
        (self.groups.iter()).map(move |group| &group.states[round % group.states.len()][..])
    }

    /// Finds what each group draws from each rail in each of its states. `None` when the master's
    /// pins together may pass more than its supply pins may.
    fn measure(&mut self) -> Option<()> {
        let circuit = &self.circuit;
        let mut system = System::new(&circuit.layout);
        let (mut walk, mut passed) = (walk(circuit), 0.0);
        for group in &mut self.groups {
            let mut most = 0.0f64;
            for state in &group.states {
                let extras: Vec<Extra> = state.iter().map(|&(put, _)| put).collect();
                let base = Conditions {
                    extras: &extras,
                    ..Conditions::NOMINAL
                };
                let now = settle(circuit, &mut walk, base)?.iterate;
                for &id in &group.parts {
                    let mut stamp = Stamp::new(&mut system, &circuit.layout, id, &now, &base);
                    element::Device::stamp(&circuit.netlist.part(id).model, &mut stamp);
                }
                for on in &extras {
                    system.conductance(on.a, on.b, on.siemens);
                    system.current(on.a, on.b, on.amps);
                }
                let mut by_row = vec![0.0; circuit.layout.size()];
                system.take_terms(&now.solution, &mut by_row);
                let from = self.rails.iter().map(|&net| match Node::from(net) {
                    Node::Row(row) => by_row[row],
                    Node::Ground => 0.0,
                });
                group.draws.push(from.collect());
                let pins = state.iter().filter(|(_, pin)| pin.is_some());
                most = most.max(pins.map(|(put, _)| put.current(&now.solution).abs()).sum());
            }
            passed += most;
        }
        let limit = self
            .rated
            .as_ref()
            .and_then(|on| on.supply_current.as_ref());
        limit
            .is_none_or(|limit| (1.0 + MARGIN) * passed <= limit.si.get())
            .then_some(())
    }

    /// Whether the lows move a held reading in any round. `None` when a load or a low tells
    /// something else in one.
    fn tell_the_same(&mut self) -> Option<bool> {
        let mut moves = false;
        for round in 0..self.rounds() {
            for pull_ups in [false, true] {
                let mut tops = std::mem::take(&mut self.tops);
                let same = self.same_in(round, pull_ups, &mut tops);
                self.tops = tops;
                moves |= same?;
            }
        }
        Some(moves)
    }

    /// [`Self::drawn`], and what all the groups draw past what they draw in round `round`.
    fn drawn_in(&self, round: usize) -> Vec<Drawn> {
        let mut drawn = self.drawn.clone();
        for (k, &net) in self.rails.iter().enumerate() {
            let past = |end: fn(f64, f64) -> f64| -> f64 {
                let groups = self.groups.iter().map(|group| {
                    let amps = group.draws.iter().map(|draws| draws[k]);
                    amps.reduce(end).unwrap_or(0.0) - group.draws[round % group.draws.len()][k]
                });
                groups.sum()
            };
            let [least, most] = [past(f64::min), past(f64::max)];
            if most - least > 1e-9 {
                let more = [[0.0, least], [0.0, most]];
                draw(&mut drawn, [net, NetId::GROUND], more);
            }
        }
        drawn
    }

    /// Whether the lows move a held reading in round `round`, with the chips' pull-ups on the bus as
    /// `pull_ups` says. `None` when a load or a low tells something else, or when a solve fails.
    fn same_in(&self, round: usize, pull_ups: bool, tops: &mut [f64]) -> Option<bool> {
        let circuit = &self.circuit;
        let drawn = self.drawn_in(round);
        let mut walk = walk(circuit);
        let mut first: Option<Told> = None;
        // What each load's solve reads with both lines high.
        let mut high: Vec<Vec<Finite>> = Vec::new();
        let mut moves = false;
        // The most each regulator has at its input, drops and gives.
        let mut regulated = vec![[0.0f64; 3]; circuit.netlist.parts().count()];
        let mut least: Vec<Vec<Extra>> = Vec::new();
        for most in 0..1usize << drawn.len() {
            let extras = self.extras(round, pull_ups, [false; 2], &drawn, most);
            least.push(self.held_by(extras)?);
        }
        for low in [[false, false], [true, false], [false, true], [true, true]] {
            let mut solves: Vec<Settled> = Vec::new();
            for (most, least) in least.iter().enumerate() {
                let mut extras = self.extras(round, pull_ups, low, &drawn, most);
                extras.extend(least);
                let base = Conditions {
                    extras: &extras,
                    ..Conditions::NOMINAL
                };
                let settled = settle(circuit, &mut walk, base)?;
                if !(first.is_none() && solves.is_empty() || settled.switched.is_empty()) {
                    return None;
                }
                solves.push(settled);
            }
            let at = Conditions::NOMINAL.at;
            let read =
                |x: &Solution| observe::observe(circuit, &self.columns, x, at, Side::Before).ok();
            let rows = solves.iter().map(|now| read(&now.iterate.solution));
            let rows: Vec<Vec<Finite>> = rows.collect::<Option<_>>()?;
            if high.is_empty() {
                high = rows.clone();
            }
            moves |= high
                .iter()
                .zip(&rows)
                .any(|(high, row)| self.moves(high, row));
            for (x, chips) in past_the_ends(&solves) {
                let x = &x;
                if low == [false; 2] {
                    for (top, &rail) in tops.iter_mut().zip(&self.rails) {
                        *top = top.max(x.voltage(rail));
                    }
                }
                let row = read(x)?;
                let mut ratings = self.ratings.clone();
                ratings.sample(at, &row, &walk.3, chips);
                let warned: BTreeSet<_> = (ratings.findings().iter())
                    .flat_map(|found| found.refs().into_iter().map(|of| (found.code(), of)))
                    .collect();
                let heats = warned.iter().any(|(code, _)| HEATS.contains(code));
                if heats || self.passes_a_pin(round, x) || self.reads_between(round, x) {
                    return None;
                }
                for ((_, part), most) in circuit.netlist.parts().zip(&mut regulated) {
                    let Model::LinearRegulator(reg) = &part.model else {
                        continue;
                    };
                    let of = Ref::Quantity(part.name.clone(), Quantity::Iout);
                    let given = row[self.columns.index(&of)?].get();
                    let [input, output, gnd] = reg.pins.map(|net| x.voltage(net));
                    let now = [input - gnd, input - output, given];
                    *most = [0, 1, 2].map(|k| most[k].max(now[k]));
                    let [input, drops, gives] = *most;
                    let own = input * crate::chip::regulator::evaluate(reg, gives, input).ig;
                    let limit = reg.max_power.as_ref();
                    if limit.is_some_and(|limit| drops * gives + own > limit.si.get()) {
                        return None;
                    }
                }
                let levels = circuit.watches.levels(x, None, Undriven::NONE);
                let slots = 0..circuit.actives.len();
                let reads = slots.flat_map(|k| levels.of(circuit.active_watches(k)));
                let mut told: Told = (warned, reads.copied().collect());
                let mut first = first.get_or_insert_with(|| told.clone()).clone();
                // The records say what a low line's own pins see.
                let lows = self.own.iter().zip(low).filter(|&(_, low)| low);
                for (pins, reads) in lows.map(|(own, _)| own) {
                    for told in [&mut first, &mut told] {
                        told.0.retain(|(_, of)| !pins.contains(of));
                        reads.iter().for_each(|&k| told.1[k] = false);
                    }
                }
                if first != told {
                    return None;
                }
            }
        }
        Some(moves)
    }

    /// Whether a held reading is further from `high` in `row` than its bar.
    fn moves(&self, high: &[Finite], row: &[Finite]) -> bool {
        self.held.iter().any(|&(column, [small, by])| {
            let [high, now] = [high, row].map(|of| of[column].get());
            let bar = if now.abs() < small {
                by
            } else {
                READING_BAR * now.abs()
            };
            (high - now).abs() > bar
        })
    }

    /// The least that has to be drawn past `extras`, which has both lines high, for each of
    /// [`Self::holding`] to hold its rail. Every load that lets the bus run as records draws that or
    /// more, and a low only makes a regulator give more. `None` when a solve fails.
    fn held_by(&self, extras: Vec<Extra>) -> Option<Vec<Extra>> {
        let circuit = &self.circuit;
        let mut walk = walk(circuit);
        let mut off: Vec<(usize, Extra)> = Vec::new();
        for _ in 0..=self.holding.len() {
            let clamps = off.iter().map(|&(_, clamp)| clamp);
            let with: Vec<Extra> = extras.iter().copied().chain(clamps).collect();
            let base = Conditions {
                extras: &with,
                ..Conditions::NOMINAL
            };
            let x = settle(circuit, &mut walk, base)?.iterate.solution;
            let more: Vec<(usize, Extra)> = (self.holding.iter().enumerate())
                .filter(|&(k, held)| held.form.at(&x) < 0.0 && off.iter().all(|&(o, _)| o != k))
                .map(|(k, held)| {
                    let volts = x.voltage(held.rail) + held.form.at(&x);
                    let nets = [held.rail, NetId::GROUND];
                    (k, extra(nets, CLAMP, -CLAMP * volts))
                })
                .collect();
            if more.is_empty() {
                let draws = off
                    .iter()
                    .map(|&(_, clamp)| extra([clamp.a, clamp.b], 0.0, clamp.current(&x).max(0.0)));
                return Some(draws.collect());
            }
            off.extend(more);
        }
        None
    }

    /// What the circuit has besides itself in round `round` with the lines `low`, and each of
    /// `drawn` whose bit of `most` is set at its most.
    fn extras(
        &self,
        round: usize,
        pull_ups: bool,
        low: [bool; 2],
        drawn: &[Drawn],
        most: usize,
    ) -> Vec<Extra> {
        let outputs = &self.circuit.actives[self.master].outputs;
        let mut extras: Vec<Extra> = self.states(round).flatten().map(|&(put, _)| put).collect();
        for (line, low) in self.lines.into_iter().zip(low) {
            let own = outputs.iter().filter(|output| output.pin == line);
            extras.extend(own.filter(|_| low).map(|output| stage(output, false)));
        }
        let chips = self.circuit.actives.iter().flat_map(|chip| &chip.outputs);
        let on_bus = chips.filter(|output| pull_ups && self.lines.contains(&output.pin));
        extras.extend(on_bus.filter_map(pulled_up));
        for (k, &(nets, ends)) in drawn.iter().enumerate() {
            let [siemens, amps] = ends[most >> k & 1];
            extras.push(extra(nets, siemens, amps));
        }
        extras
    }

    /// Whether one of the master's pins passes more than it may in `x`.
    fn passes_a_pin(&self, round: usize, x: &Solution) -> bool {
        let limits = self
            .rated
            .as_ref()
            .and_then(|rated| rated.pin_current.as_ref());
        self.states(round).flatten().any(|(put, pin)| {
            // From the pin into the chip.
            let amps = put.current(x);
            let limit = match (limits, pin) {
                (Some(PinCurrent::Each(most)), Some(_)) => Some(most),
                (Some(PinCurrent::Ways(ways)), &Some(k)) => {
                    ways[k][usize::from(amps > 0.0)].as_ref()
                }
                _ => None,
            };
            limit.is_some_and(|most| amps.abs() > most.si.get())
        })
    }

    /// Whether a logic input off the bus sits between the levels its sheet guarantees in `x`.
    fn reads_between(&self, round: usize, x: &Solution) -> bool {
        let chips = self.circuit.netlist.parts();
        let chips = chips.filter_map(|(_, part)| match &part.model {
            Model::Chip(chip) => Some(chip),
            _ => None,
        });
        let outputs = &self.circuit.actives[self.master].outputs;
        // Nothing but leakage may hold one while the master's pin on it is off.
        let loose = |net| {
            let mut puts = self.states(round).flatten();
            !puts.any(|(put, pin)| pin.is_some() && put.a == net)
                && outputs.iter().any(|output| output.pin == net)
        };
        chips.flat_map(crate::chip::input_bands).any(|band| {
            let volts = |net| x.voltage(net) - x.voltage(band.gnd);
            let [low, high, ..] = band.volts_at(volts(band.vcc));
            let at = volts(band.net);
            at > low && at < high && !self.lines.contains(&band.net) && !loose(band.net)
        })
    }
}

/// Where a solve starts: from the last one, or from power-on.
type Walk = (Solver, Iterate, Vec<crate::chip::State>, Vec<Core>);

fn walk(circuit: &Circuit) -> Walk {
    let (solver, start) = (Solver::new(&circuit.layout), Iterate::initial(circuit));
    (
        solver,
        start,
        circuit.power_on(),
        Actives::power_on(circuit),
    )
}

fn settle(circuit: &Circuit, walk: &mut Walk, base: Conditions<'_>) -> Option<Settled> {
    let (solver, start, chips, cores) = walk;
    let from = (start.clone(), chips.clone());
    let settled = op::settle(
        circuit,
        solver,
        base,
        from.0,
        None,
        from.1,
        cores,
        &[],
        None,
        OP_BUDGET,
    );
    let settled = settled.ok()?;
    let switched = settled.switched.iter();
    switched.for_each(|&(k, switch)| cores[k].apply_gate_switch(switch));
    (*start, *chips) = (settled.iterate.clone(), settled.chips.clone());
    Some(settled)
}

/// `solves`, whose loads alone differ, each with every reading [`MARGIN`] past where it is on its
/// way from one end to the other.
fn past_the_ends(solves: &[Settled]) -> impl Iterator<Item = (Solution, &[crate::chip::State])> {
    let of = |settled: &'_ Settled| settled.iterate.solution.components().to_vec();
    let mut ends: Vec<[f64; 2]> = of(&solves[0]).into_iter().map(|x| [x, x]).collect();
    for x in solves.iter().map(of) {
        let ends = ends.iter_mut().zip(x);
        ends.for_each(|(ends, x)| *ends = [ends[0].min(x), ends[1].max(x)]);
    }
    solves.iter().map(move |settled| {
        let past = |(x, [low, high]): (f64, &[f64; 2])| x + MARGIN * (2.0 * x - low - high);
        let x: Vec<f64> = of(settled).into_iter().zip(&ends).map(past).collect();
        (x.into(), &settled.chips[..])
    })
}

/// Adds `more` to what `drawn` has between `nets`.
fn draw(drawn: &mut Vec<Drawn>, nets: [NetId; 2], more: [[f64; 2]; 2]) {
    match drawn.iter_mut().find(|(on, _)| *on == nets) {
        Some((_, sum)) => *sum = [0, 1].map(|end| [0, 1].map(|k| sum[end][k] + more[end][k])),
        None => drawn.push((nets, more)),
    }
}

fn extra([a, b]: [NetId; 2], siemens: f64, amps: f64) -> Extra {
    Extra {
        part: None,
        a,
        b,
        siemens,
        amps,
    }
}

/// `output` driven `high` or low.
fn stage(output: &Output, high: bool) -> Extra {
    let (stage, rail) = [(output.low, output.gnd), (output.high, output.vcc)][usize::from(high)];
    let siemens = 1.0 / stage.resistance;
    let amps = stage.drop * siemens;
    extra([output.pin, rail], siemens, if high { amps } else { -amps })
}

/// The strongest pull-up of `output`.
fn pulled_up(output: &Output) -> Option<Extra> {
    strongest_pull_up(output).map(|ohms| extra([output.pin, output.vcc], 1.0 / ohms, 0.0))
}

/// The groups of nets off `rails` and `lines`, each with every state it can be in: each of the
/// master's pins off, pulled up, low or high, each button pressed or not, and each capacitor behind
/// a resistor as it is or empty, as at power-on.
///
/// A pin with nothing between it and a button, a capacitor, a source, a rail or ground is only an
/// input there. Those are the outputs this gives too. Driving one may short it, which is the user's
/// own mistake, and then how much it is over decides when it warns.
///
/// `None` when a group has more than [`MOST_STATES`], when a button is on a rail, when another chip
/// drives parts on its own pin, or, for a master that `measures`, when one of its analog inputs
/// reads a capacitor, which remembers what the lows did to its supply.
fn groups(
    circuit: &Circuit,
    master: usize,
    lines: [NetId; 2],
    rails: &BTreeSet<NetId>,
    measures: bool,
) -> Option<(Vec<Group>, Vec<usize>)> {
    let (netlist, chip) = (&circuit.netlist, &circuit.actives[master]);
    let mut seen: BTreeSet<NetId> = rails.iter().copied().chain(lines).collect();
    seen.insert(NetId::GROUND);
    // One it drives from power-on, such as a serial port's, idles so.
    let free = |k: usize| chip.core.drive()[k] == Drive::Off;
    let outputs = || chip.outputs.iter().enumerate().filter(|&(k, _)| free(k));
    let straight = |net: NetId| {
        let holds = |model: &Model| {
            matches!(
                model,
                Model::Switch(_) | Model::Capacitor(_) | Model::VoltageSource(_)
            )
        };
        net == NetId::GROUND
            || rails.contains(&net)
            || on(netlist, net).any(|(_, model)| holds(model))
    };
    let shorted = outputs().filter(|(_, output)| straight(output.pin));
    let inputs: Vec<usize> = shorted.map(|(k, _)| k).collect();
    let mut groups = Vec::new();
    let mut buttons = 0;
    for (net, _) in netlist.nets() {
        let mut nets: Vec<NetId> = seen.insert(net).then_some(net).into_iter().collect();
        let mut parts = BTreeSet::new();
        let mut choices: Vec<Vec<Put>> = Vec::new();
        let (mut reads, mut foreign, mut capacitors) = (false, false, 0);
        let mut next = 0;
        while let Some(&net) = nets.get(next) {
            next += 1;
            for (id, model) in on(netlist, net) {
                if !matches!(model, Model::Chip(_)) && parts.insert(id) {
                    nets.extend(model.pins().iter().filter(|&&pin| seen.insert(pin)));
                    choices.extend(contact(netlist, model));
                    capacitors += usize::from(matches!(model, Model::Capacitor(_)));
                    buttons += usize::from(matches!(model, Model::Switch(_)));
                }
            }
            let at = |signal: &Signal| {
                signal
                    .terms
                    .iter()
                    .any(|&(node, _)| node == Node::from(net))
            };
            reads |= chip.samples.iter().any(at);
            let drives = |other: &crate::active::Chip| other.outputs.iter().any(|o| o.pin == net);
            let mut others = circuit.actives.iter().enumerate();
            foreign |= others.any(|(slot, other)| slot != master && drives(other));
            let alone = on(netlist, net).count() == 1;
            let mine = outputs().filter(|&(_, output)| output.pin == net && !alone);
            choices.extend(mine.map(|(k, output)| stages(k, output, !inputs.contains(&k))));
        }
        if foreign && !parts.is_empty()
            || measures && reads && (1..parts.len()).contains(&capacitors)
        {
            return None;
        }
        let mut states: Vec<Vec<Put>> = vec![Vec::new()];
        for choice in choices {
            let with = |state: Vec<Put>| {
                let one = move |&put: &Put| [&state[..], &[put]].concat();
                choice.iter().map(one).collect::<Vec<_>>()
            };
            states = states.into_iter().flat_map(with).collect();
            if states.len() > MOST_STATES {
                return None;
            }
        }
        // One with a single state draws the same whatever happens.
        if states.len() > 1 {
            let draws = Vec::new();
            groups.push(Group {
                parts,
                states,
                draws,
            });
        }
    }
    let switches = netlist
        .parts()
        .filter(|(_, part)| matches!(part.model, Model::Switch(_)));
    (switches.count() == buttons).then_some((groups, inputs))
}

/// Output `k` off and pulled up, and low and high when it `drives`.
fn stages(k: usize, output: &Output, drives: bool) -> Vec<Put> {
    let off = extra([output.pin, output.gnd], 0.0, 0.0);
    let driven = [false, true].map(|high| (stage(output, high), Some(k)));
    let held = [Some(off), pulled_up(output)].into_iter().flatten();
    let driven = driven.into_iter().filter(|_| drives);
    held.map(|put| (put, None)).chain(driven).collect()
}

/// A button open and closed, or a capacitor behind a resistor as it is and empty, past what the
/// circuit has at power-on. `None` for any other part.
fn contact(netlist: &Netlist, model: &Model) -> Option<Vec<Put>> {
    let (pins, siemens) = match model {
        Model::Switch(switch) => {
            let siemens = |contact| 1.0 / switch.resistance(contact).si.get();
            let now = siemens(*Side::Before.read(&switch.schedule, Conditions::NOMINAL.at));
            let ends = [Contact::Open, Contact::Closed];
            (switch.pins, ends.map(|to| siemens(to) - now))
        }
        Model::Capacitor(c) if !c.pins.iter().any(|&net| charges(netlist, net)) => {
            (c.pins, [0.0, 1.0])
        }
        _ => return None,
    };
    let put = |siemens| (extra(pins, siemens, 0.0), None);
    Some(siemens.map(put).to_vec())
}

#[cfg(test)]
mod tests {
    use super::HEATS;
    use crate::diagnostic::{GROUPS, Group};

    /// What the solves at the extremes tell, or what follows from the levels and supplies there.
    const JUDGED: &[&str] = &[
        "rating.voltage",
        "rating.supply_low",
        "rating.supply_reversed",
        "chip.supply_low",
        "chip.input_level",
        "chip.unsettled",
        "chip.supply_cycling",
        "chip.restart",
        "chip.power_on_restart",
        "chip.strap",
        "chip.floating_input",
        "chip.link_levels",
    ];

    /// What no rail decides: the wiring, the firmware, the network, the room's temperature, or the
    /// bus's own bytes and edges, which the records carry.
    const NO_RAIL: &[&str] = &[
        "net.floating",
        "net.undriven",
        "net.short",
        "net.slow_edge",
        "scene.no_supply",
        "scene.shorted",
        "scene.led_no_resistor",
        "scene.unconnected",
        "scene.no_model",
        "chip.protocol",
        "chip.link_miswired",
        "chip.link_unsupported",
        "chip.halted",
        "chip.watchdog",
        "chip.crashed",
        "chip.stack_overflow",
        "chip.data_overwritten",
        "chip.fault_restart",
        "chip.flash_pin",
        "chip.unmodeled_feature",
        "chip.unsupported_instruction",
        "chip.unmapped_fetch",
        "chip.unsupported_setting",
        "chip.efuse_program",
        "chip.flash_command",
        "chip.unsupported_clock",
        "chip.unmapped_load",
        "chip.psram_past_end",
        "chip.unmodeled_register",
        "trace.too_large",
        "trace.row_interpolated",
        "rating.temperature",
        "capacitor.power_on_surge",
        "network.http",
        "network.tls",
        "network.dns",
        "network.join",
        "network.unreachable",
    ];

    /// A new code goes in one of the lists. One a rail may decide needs [`super::Told`] to tell it.
    #[test]
    fn every_code_says_whether_the_lows_may_decide_it() {
        for &(code, group) in GROUPS {
            let lists = [&HEATS[..], JUDGED, NO_RAIL];
            let named = lists.iter().filter(|list| list.contains(&code)).count();
            let runs = !matches!(group, Group::Input | Group::Solver | Group::Lint);
            assert_eq!(named, usize::from(runs), "{code}");
        }
    }
}
