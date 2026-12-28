//! Whether the lows of an I2C bus can decide an answer.
//!
//! A bus of records moves no line, so the solved circuit has none of what its lows take from the
//! rails. Where its pull-ups go to several rails, or a line sits near a limit, that may be what a
//! warning or a level hangs on. So the build solves the circuit itself at the ends of what the
//! run can do to its rails: each chip at its least and its most, and each line high and low. The
//! run's own rating checks judge each solve. The lows decide nothing when all of them tell the
//! same, and none of them shows a current or a power over its limit, since how much it is over
//! says when it warns.
//!
//! That holds only for parts whose currents go one way with the voltages on them, and that stay
//! as they are while the bus runs. [`farads`] lists those, each with all its fields. A new kind or
//! field compiles only once it is there.

use std::collections::{BTreeMap, BTreeSet};

use orbe_model::Drive;

use super::i2c_records::strongest_pull_up;
use crate::active::{Actives, Core, Output};
use crate::chip::LinearRegulator;
use crate::device::bmp280::model::{Bme280Sensor, Bmp280Sensor, Load, Sensor};
use crate::device::mpu6050::model::MEASURING_A;
use crate::element;
use crate::mna::{Node, Solution, Solver, Stamp, System};
use crate::name::{Name, Quantity, Ref};
use crate::netlist::{Chip as ChipModel, Contact, Model, NetId, Netlist, PartId};
use crate::newton::{Circuit, Conditions, Extra, Iterate, Side};
use crate::observe::{self, Columns};
use crate::op::{self, OP_BUDGET, Settled};
use crate::passive::{Capacitor, Potentiometer, Resistor, Switch, VoltageSource};
use crate::ratings::{PinCurrent, PinRatings, Ratings, Timing};
use crate::semiconductor::Junction;
use crate::watch::Signal;

/// Farad on the rails that leave an analog reading after a transfer within 3.5 uV of its edges on a
/// Nano or an Uno, whose supply is what they measure against. With 10 uF it is 0.3 mV off, and with
/// 100 uF 0.8 mV.
const SETTLED_FARADS: f64 = 2.3e-6;

/// Ohm. A capacitor behind this much takes and gives too little to move a rail.
const APART_OHMS: f64 = 1000.0;

/// How far past the most it draws each chip is taken.
const PAST_MOST: f64 = 1.1;

/// Codes whose warnings start when a current or a power has been over for long enough.
const HEATS: [&str; 3] = ["rating.current", "rating.power", "regulator.current_limit"];

/// Whether whole bytes on `lines`, the bus of `master`, tell what its edges would in `netlist`.
/// `several` says that its pull-ups go to several rails, and `measures` that `master` reads analog
/// voltages against the supply the lows load.
pub(super) fn lows_decide_nothing(
    netlist: &Netlist,
    master: PartId,
    lines: [NetId; 2],
    several: bool,
    measures: bool,
) -> bool {
    farads(netlist, master, several).is_some_and(|farads| !measures || farads <= SETTLED_FARADS)
        && Extremes::new(netlist, master, lines, measures)
            .is_some_and(|extremes| extremes.tell_the_same())
}

/// Farad of every capacitor a rail charges, a supply's own input too. With pull-ups to one rail,
/// `several` is false and one on a regulator's output doesn't count. `None` when `netlist` holds a
/// part that isn't one of these: a switch other than a button to ground, a source that changes, a
/// transistor, a coil, or a chip [`most_drawn`] doesn't know.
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
                max_voltage: _,
            }) => {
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

/// A stage of a pin, a pull-up, a contact or an empty capacitor.
#[derive(Clone, Copy)]
struct Put {
    extra: Extra,
    /// For a stage of one of the master's pins, its output, and whether a source is on its net.
    pin: Option<(usize, bool)>,
}

/// Nets that meet off the rails, with the parts on them other than chips, and each state the
/// sketch and the user can bring them in.
struct Group {
    parts: BTreeSet<PartId>,
    states: Vec<Vec<Put>>,
}

impl Group {
    fn state(&self, round: usize) -> &[Put] {
        &self.states[round % self.states.len()]
    }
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
    drawn: Vec<Drawn>,
    groups: Vec<Group>,
    /// Ampere the groups draw from each rail in each round.
    taken: Vec<BTreeMap<NetId, f64>>,
}

impl Extremes {
    /// `None` when a group is not one the solves can stand for, as [`groups`] says, when the
    /// master's pins together may pass more than its supply pins may, or when a solve fails.
    fn new(
        netlist: &Netlist,
        master: PartId,
        lines: [NetId; 2],
        measures: bool,
    ) -> Option<Extremes> {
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
                let most = PAST_MOST * most_drawn(model)?;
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
        let rails = rails(&circuit);
        let mut extremes = Extremes {
            columns,
            ratings,
            master: slot,
            lines,
            own,
            drawn,
            groups: groups(&circuit, slot, lines, &rails, measures)?,
            taken: Vec::new(),
            circuit,
        };
        extremes.measure(&rails)?;
        Some(extremes)
    }

    fn rounds(&self) -> usize {
        let states = self.groups.iter().map(|group| group.states.len());
        states.max().unwrap_or(1)
    }

    /// Finds what the groups draw from `rails` in each round, and adds the ends of it to what is
    /// drawn from them.
    fn measure(&mut self, rails: &BTreeSet<NetId>) -> Option<()> {
        // By group, the least and the most from each rail, and the most its pins pass.
        let mut ends = vec![(BTreeMap::<NetId, [f64; 2]>::new(), 0.0f64); self.groups.len()];
        for round in 0..self.rounds() {
            let extras = self.extras(round, false, [false; 2], 0);
            let base = Conditions {
                extras: &extras,
                ..Conditions::NOMINAL
            };
            let settled = Walk::new(&self.circuit).settle(&self.circuit, base)?;
            let mut taken = BTreeMap::new();
            for (group, (ends, passed)) in self.groups.iter().zip(&mut ends) {
                let state = group.state(round);
                let by_net = self.drawn_by(group, state, &base, &settled.iterate);
                for &net in rails {
                    let Node::Row(row) = Node::from(net) else {
                        continue;
                    };
                    let amps = by_net[row];
                    *taken.entry(net).or_insert(0.0) += amps;
                    let [least, most] = ends.entry(net).or_insert([amps; 2]);
                    (*least, *most) = (least.min(amps), most.max(amps));
                }
                let pins = state.iter().filter(|put| put.pin.is_some());
                let amps = pins.map(|put| put.extra.current(&settled.iterate.solution).abs());
                *passed = passed.max(amps.sum());
            }
            self.taken.push(taken);
        }
        let most = self.pin_ratings().and_then(|rated| rated.supply_current);
        let passed: f64 = ends.iter().map(|(_, passed)| passed).sum();
        if most.is_some_and(|most| passed > most.si.get()) {
            return None;
        }
        for &net in rails {
            let ends = ends.iter().filter_map(|(ends, _)| ends.get(&net));
            let [least, most] = ends.fold([0.0; 2], |[a, b], [c, d]| [a + c, b + d]);
            // Read with the rails at their highest, where a group draws the most.
            if most - least > 1e-9 {
                let ends = [[0.0, least], [0.0, most]];
                draw(&mut self.drawn, [net, NetId::GROUND], ends);
            } else {
                // Every state draws the same there, as the circuit does by itself.
                self.taken.iter_mut().for_each(|taken| {
                    taken.remove(&net);
                });
            }
        }
        Some(())
    }

    /// Ampere that `group` in `state` takes from each net in the solve `iterate`, by row.
    fn drawn_by(
        &self,
        group: &Group,
        state: &[Put],
        base: &Conditions<'_>,
        iterate: &Iterate,
    ) -> Vec<f64> {
        let layout = &self.circuit.layout;
        let mut system = System::new(layout);
        for &id in &group.parts {
            let mut stamp = Stamp::new(&mut system, layout, id, iterate, base);
            element::Device::stamp(&self.circuit.netlist.part(id).model, &mut stamp);
        }
        let mut by_net = vec![0.0; layout.size()];
        system.take_terms(&iterate.solution, &mut by_net);
        for put in state {
            let amps = put.extra.current(&iterate.solution);
            for (net, amps) in [(put.extra.a, amps), (put.extra.b, -amps)] {
                if let Node::Row(row) = Node::from(net) {
                    by_net[row] += amps;
                }
            }
        }
        by_net
    }

    fn tell_the_same(&self) -> bool {
        (0..self.rounds()).all(|round| {
            [false, true]
                .into_iter()
                .all(|pull_ups| self.same_in(round, pull_ups) == Some(true))
        })
    }

    /// Whether every load and every low tell the same in round `round`, with the chips' pull-ups on
    /// the bus as `pull_ups` says. `None` when a solve fails.
    fn same_in(&self, round: usize, pull_ups: bool) -> Option<bool> {
        let circuit = &self.circuit;
        let mut walk = Walk::new(circuit);
        let mut first: Option<Told> = None;
        // The most each regulator has at its input, drops and gives.
        let mut regulated = vec![[0.0f64; 3]; circuit.netlist.parts().count()];
        for corner in 0..1usize << (self.drawn.len() + 2) {
            let low = [corner & 1 == 1, corner & 2 == 2];
            let extras = self.extras(round, pull_ups, low, corner >> 2);
            let base = Conditions {
                extras: &extras,
                ..Conditions::NOMINAL
            };
            let settled = walk.settle(circuit, base)?;
            if first.is_some() && !settled.switched.is_empty() {
                return Some(false);
            }
            let x = &settled.iterate.solution;
            let at = base.at;
            let row = observe::observe(circuit, &self.columns, x, at, Side::Before).ok()?;
            let mut ratings = self.ratings.clone();
            ratings.sample(at, &row, &walk.cores, &settled.chips);
            let findings = ratings.findings();
            let warned: BTreeSet<_> = (findings.iter())
                .flat_map(|found| found.refs().into_iter().map(|of| (found.code(), of)))
                .collect();
            let heats = warned.iter().any(|(code, _)| HEATS.contains(code));
            if heats || self.passes_a_pin(round, x) || self.reads_between(round, x) {
                return Some(false);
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
                    return Some(false);
                }
            }
            let slots = 0..circuit.actives.len();
            let reads = slots.flat_map(|k| settled.levels.of(circuit.active_watches(k)));
            let mut told: Told = (warned, reads.copied().collect());
            match &first {
                None => first = Some(told),
                Some(first) => {
                    // The records say what a low line's own pins see.
                    let mut first = first.clone();
                    let lows = self.own.iter().zip(low).filter(|&(_, low)| low);
                    for (pins, reads) in lows.map(|(own, _)| own) {
                        for told in [&mut first, &mut told] {
                            told.0.retain(|(_, of)| !pins.contains(of));
                            reads.iter().for_each(|&k| told.1[k] = false);
                        }
                    }
                    if first != told {
                        return Some(false);
                    }
                }
            }
        }
        Some(true)
    }

    /// What the circuit has besides itself in round `round` with the lines `low`, and each of
    /// [`Self::drawn`] whose bit of `most` is set at its most.
    fn extras(&self, round: usize, pull_ups: bool, low: [bool; 2], most: usize) -> Vec<Extra> {
        let outputs = &self.circuit.actives[self.master].outputs;
        let states = self.groups.iter().flat_map(|group| group.state(round));
        let mut extras: Vec<Extra> = states.map(|put| put.extra).collect();
        for (line, low) in self.lines.into_iter().zip(low) {
            let own = outputs.iter().filter(|output| output.pin == line);
            extras.extend(own.filter(|_| low).map(|output| stage(output, false)));
        }
        let chips = self.circuit.actives.iter().flat_map(|chip| &chip.outputs);
        let on_bus = chips.filter(|output| pull_ups && self.lines.contains(&output.pin));
        extras.extend(on_bus.filter_map(pulled_up));
        for (k, &(nets, ends)) in self.drawn.iter().enumerate() {
            let [siemens, amps] = ends[most >> k & 1];
            extras.push(extra(nets, siemens, amps));
        }
        let taken = self.taken.get(round).into_iter().flatten();
        extras.extend(taken.map(|(&net, &amps)| extra([net, NetId::GROUND], 0.0, -amps)));
        extras
    }

    fn pin_ratings(&self) -> Option<PinRatings> {
        let id = self.circuit.actives[self.master].part?;
        match &self.circuit.netlist.part(id).model {
            Model::Chip(model) => crate::chip::pin_ratings(model),
            _ => None,
        }
    }

    /// The stages of the master's pins in round `round`, each with its output and whether a source
    /// is on its net.
    fn driven(&self, round: usize) -> impl Iterator<Item = (Extra, usize, bool)> {
        let states = (self.groups.iter()).flat_map(move |group| group.state(round));
        states.filter_map(|put| put.pin.map(|(k, sent)| (put.extra, k, sent)))
    }

    /// Whether one of the master's pins passes more than it may in `x`. One against a source is the
    /// user's own mistake.
    fn passes_a_pin(&self, round: usize, x: &Solution) -> bool {
        let Some(limits) = self.pin_ratings().and_then(|rated| rated.pin_current) else {
            return false;
        };
        self.driven(round).any(|(stage, k, sent)| {
            // From the pin into the chip.
            let amps = stage.current(x);
            let limit = match &limits {
                PinCurrent::Each(most) => Some(most),
                PinCurrent::Ways(ways) => ways[k][usize::from(amps > 0.0)].as_ref(),
            };
            !sent && limit.is_some_and(|most| amps.abs() > most.si.get())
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
            let driven = self.driven(round).any(|(stage, ..)| stage.a == net);
            !driven && outputs.iter().any(|output| output.pin == net)
        };
        chips.flat_map(crate::chip::input_bands).any(|band| {
            let volts = |net| x.voltage(net) - x.voltage(band.gnd);
            let [low, high, ..] = band.volts_at(volts(band.vcc));
            let at = volts(band.net);
            at > low && at < high && !self.lines.contains(&band.net) && !loose(band.net)
        })
    }
}

/// Solves of one circuit, each from the last.
struct Walk {
    solver: Solver,
    start: Iterate,
    chips: Vec<crate::chip::State>,
    cores: Vec<Core>,
}

impl Walk {
    fn new(circuit: &Circuit) -> Walk {
        Walk {
            solver: Solver::new(&circuit.layout),
            start: Iterate::initial(circuit),
            chips: circuit.power_on(),
            cores: Actives::power_on(circuit),
        }
    }

    fn settle(&mut self, circuit: &Circuit, base: Conditions<'_>) -> Option<Settled> {
        let settled = op::settle(
            circuit,
            &mut self.solver,
            base,
            self.start.clone(),
            None,
            self.chips.clone(),
            &self.cores,
            &[],
            None,
            OP_BUDGET,
        );
        let settled = settled.ok()?;
        let switched = settled.switched.iter();
        switched.for_each(|&(k, switch)| self.cores[k].apply_gate_switch(switch));
        self.start.clone_from(&settled.iterate);
        self.chips.clone_from(&settled.chips);
        Some(settled)
    }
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

/// The nets a source, a regulator or a chip's supply pin is on, other than ground.
fn rails(circuit: &Circuit) -> BTreeSet<NetId> {
    let mut rails = BTreeSet::new();
    for chip in &circuit.actives {
        rails.extend(
            chip.outputs
                .iter()
                .flat_map(|output| [output.vcc, output.gnd]),
        );
        rails.extend(
            chip.supply
                .iter()
                .flat_map(|supply| [supply.vcc, supply.gnd]),
        );
        rails.extend(chip.draw.iter().flat_map(|&(vcc, gnd)| [vcc, gnd]));
    }
    for (_, part) in circuit.netlist.parts() {
        match &part.model {
            Model::LinearRegulator(reg) => rails.extend(reg.pins),
            Model::VoltageSource(source) if source.voltage.as_serial().is_none() => {
                rails.extend(source.pins);
            }
            _ => {}
        }
    }
    rails.remove(&NetId::GROUND);
    rails
}

/// The groups of nets off `rails` and `lines`, each with every state it can be in: each of the
/// master's pins off, pulled up, low or high, each button pressed or not, and each capacitor behind
/// a resistor as it is or empty, as at power-on. A pin isn't driven high where a button takes it to
/// ground, nor into an empty capacitor straight on it, which its own stage fills in microseconds.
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
) -> Option<Vec<Group>> {
    let (netlist, chip) = (&circuit.netlist, &circuit.actives[master]);
    let model = |id: PartId| &netlist.part(id).model;
    let mut seen: BTreeSet<NetId> = rails.iter().copied().chain(lines).collect();
    seen.insert(NetId::GROUND);
    let mut groups = Vec::new();
    for (net, _) in netlist.nets() {
        let mut nets: Vec<NetId> = seen.insert(net).then_some(net).into_iter().collect();
        let mut parts = BTreeSet::new();
        let mut next = 0;
        while let Some(&net) = nets.get(next) {
            next += 1;
            let here = on(netlist, net).filter(|(_, model)| !matches!(model, Model::Chip(_)));
            for (id, model) in here {
                parts.insert(id);
                nets.extend(model.pins().iter().filter(|&&pin| seen.insert(pin)));
            }
        }
        let empties = |id: &PartId| match model(*id) {
            Model::Capacitor(c) => !c.pins.iter().any(|&net| charges(netlist, net)),
            _ => false,
        };
        let capacitors = (parts.iter()).filter(|&&id| matches!(model(id), Model::Capacitor(_)));
        let capacitors = capacitors.count();
        let mut states: Vec<Vec<Put>> = vec![Vec::new()];
        let mut choose = |choices: Vec<Vec<Put>>| {
            let with =
                |state: &Vec<Put>| choices.iter().map(|c| [&state[..], c].concat()).collect();
            states = states
                .iter()
                .flat_map(|state| -> Vec<_> { with(state) })
                .collect();
            states.len() <= MOST_STATES
        };
        for &net in &nets {
            let read =
                |signal: &Signal| (signal.terms.iter()).any(|&(node, _)| node == Node::from(net));
            let mut stages = vec![Vec::new()];
            for (slot, other) in circuit.actives.iter().enumerate() {
                for (k, output) in other.outputs.iter().enumerate() {
                    if output.pin != net {
                        continue;
                    }
                    if slot != master {
                        if !parts.is_empty() {
                            return None;
                        }
                        continue;
                    }
                    // One it drives from power-on, such as a serial port's, idles so.
                    let alone = on(netlist, net).count() == 1;
                    if alone || chip.core.drive()[k] != Drive::Off {
                        continue;
                    }
                    let source = |(_, model): (_, &Model)| matches!(model, Model::VoltageSource(_));
                    let sent = on(netlist, net).any(source);
                    let pull_up = pulled_up(output).map(|extra| Put { extra, pin: None });
                    let drive = |high| Put {
                        extra: stage(output, high),
                        pin: Some((k, sent)),
                    };
                    stages.extend(
                        pull_up
                            .into_iter()
                            .chain([false, true].map(drive))
                            .map(|p| vec![p]),
                    );
                }
            }
            if measures
                && capacitors > 0
                && chip.samples.iter().any(read)
                && (parts.len() > capacitors || stages.len() > 1)
            {
                return None;
            }
            let shorts: Vec<PartId> = (parts.iter().copied())
                .filter(|&id| {
                    [net, NetId::GROUND]
                        .iter()
                        .all(|on| model(id).pins().contains(on))
                })
                .filter(|id| matches!(model(*id), Model::Switch(_)) || empties(id))
                .collect();
            let mut choices = Vec::new();
            for shorted in std::iter::once(None).chain(shorts.iter().copied().map(Some)) {
                let contacts: Vec<Put> = (shorts.iter())
                    .filter_map(|&id| short(model(id), shorted == Some(id)))
                    .collect();
                let high = |stage: &&Vec<Put>| {
                    stage
                        .iter()
                        .any(|put| put.pin.is_some() && put.extra.b == chip.outputs[0].vcc)
                };
                let stages = stages
                    .iter()
                    .filter(|stage| shorted.is_none() || !high(stage));
                choices.extend(stages.map(|stage| [&contacts[..], stage].concat()));
            }
            if !choose(choices) {
                return None;
            }
        }
        for id in parts.iter().filter(|id| empties(id)) {
            let grounded = model(*id).pins().contains(&NetId::GROUND);
            if !grounded
                && !choose(vec![
                    Vec::new(),
                    short(model(*id), true).into_iter().collect(),
                ])
            {
                return None;
            }
        }
        if !nets.is_empty() {
            groups.push(Group { parts, states });
        }
    }
    let grouped = |id| groups.iter().any(|group: &Group| group.parts.contains(&id));
    let mut switches = netlist
        .parts()
        .filter(|(_, part)| matches!(part.model, Model::Switch(_)));
    switches.all(|(id, _)| grouped(id)).then_some(groups)
}

/// Switch `model` as `closed` says, or an empty capacitor, past what it is at power-on.
fn short(model: &Model, closed: bool) -> Option<Put> {
    let extra = match model {
        Model::Switch(switch) => {
            let siemens = |contact| 1.0 / switch.resistance(contact).si.get();
            let now = Side::Before.read(&switch.schedule, Conditions::NOMINAL.at);
            let to = [Contact::Open, Contact::Closed][usize::from(closed)];
            extra(switch.pins, siemens(to) - siemens(*now), 0.0)
        }
        Model::Capacitor(c) if closed => extra(c.pins, 1.0, 0.0),
        _ => return None,
    };
    Some(Put { extra, pin: None })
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
