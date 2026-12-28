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

use std::collections::BTreeSet;

use orbe_model::Drive;

use super::i2c_records::strongest_pull_up;
use crate::active::{Actives, Output};
use crate::chip::LinearRegulator;
use crate::device::bmp280::model::{Bme280Sensor, Bmp280Sensor, Load, Sensor};
use crate::device::mpu6050::model::MEASURING_A;
use crate::mna::{Node, Solver};
use crate::name::{Name, Ref};
use crate::netlist::{Chip as ChipModel, Contact, Model, NetId, Netlist, PartId};
use crate::newton::{Circuit, Conditions, Extra, Iterate, Side};
use crate::observe::{self, Columns};
use crate::op::{self, OP_BUDGET};
use crate::passive::{Capacitor, Potentiometer, Resistor, Switch, VoltageSource};
use crate::ratings::{PinCurrent, Ratings, Timing};
use crate::semiconductor::Junction;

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
        && Extremes::new(netlist, master, lines).is_some_and(|extremes| extremes.tell_the_same())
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

/// A supply, `VCC` and ground, and what the chips on it draw past what they draw at power-on:
/// siemens at least, siemens at most and ampere at most.
type Drawn = ([NetId; 2], [f64; 3]);

/// What the sketch and the user hold: the chips' pull-ups on the bus, the buttons, and the
/// master's other pins, which are all off, all high or all low. With the buttons pressed, the
/// capacitors behind a resistor are empty, as at power-on.
#[derive(Clone, Copy)]
struct Held {
    pull_ups: bool,
    pressed: bool,
    pins: Option<bool>,
}

/// What a solve tells: each warning with what it is about, and each level a chip reads.
type Told = (BTreeSet<(&'static str, Ref)>, Vec<bool>);

struct Extremes {
    circuit: Circuit,
    columns: Columns,
    ratings: Ratings,
    master: usize,
    lines: [NetId; 2],
    /// The pins on each line, and the watches that read it.
    own: [(BTreeSet<Ref>, Vec<usize>); 2],
    drawn: Vec<Drawn>,
    /// The master's outputs with something else on their nets, and whether that is a source.
    pins: Vec<(usize, bool)>,
}

impl Extremes {
    fn new(netlist: &Netlist, master: PartId, lines: [NetId; 2]) -> Option<Extremes> {
        let circuit = Circuit::on_edges(netlist.clone()).ok()?;
        let columns = Columns::new(netlist);
        let gates = circuit.gate_states();
        let ratings = Ratings::new(netlist, &circuit.actives, gates, &columns, Timing::Point);
        let mut drawn: Vec<Drawn> = Vec::new();
        let mut draw =
            |nets: [NetId; 2], more: [f64; 3]| match drawn.iter_mut().find(|(on, _)| *on == nets) {
                Some((_, sum)) => *sum = [0, 1, 2].map(|k| sum[k] + more[k]),
                None => drawn.push((nets, more)),
            };
        for chip in &circuit.actives {
            if let Some(supply) = &chip.supply {
                let all = || supply.conductances.iter().copied();
                let now = supply.conductances[usize::from(chip.core.load())];
                let [least, most] = [all().reduce(f64::min)?, all().reduce(f64::max)?];
                draw([supply.vcc, supply.gnd], [least - now, most - now, 0.0]);
            }
            if let (Some((vcc, gnd)), Some(id)) = (chip.draw, chip.part)
                && let Model::Chip(model) = &netlist.part(id).model
            {
                draw([vcc, gnd], [0.0, 0.0, PAST_MOST * most_drawn(model)?]);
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
        let outputs = circuit.actives[slot].outputs.iter().enumerate();
        // One it drives from power-on, such as a serial port's, idles so.
        let free = |k: usize| circuit.actives[slot].core.drive()[k] == Drive::Off;
        let pins = outputs.filter(|&(k, output)| free(k) && !lines.contains(&output.pin));
        let pins = pins.filter_map(|(k, output)| {
            let others = || on(netlist, output.pin).filter(|&(id, _)| id != master);
            others().next()?;
            let source = |(_, model): (_, &Model)| matches!(model, Model::VoltageSource(_));
            Some((k, others().any(source)))
        });
        let pins = pins.collect();
        Some(Extremes {
            columns,
            ratings,
            master: slot,
            lines,
            own,
            drawn,
            pins,
            circuit,
        })
    }

    fn tell_the_same(&self) -> bool {
        // A pin a button takes to ground isn't driven high while it is pressed.
        const HOLDS: [(bool, Option<bool>); 4] = [
            (false, None),
            (true, None),
            (false, Some(true)),
            (true, Some(false)),
        ];
        [false, true].into_iter().all(|pull_ups| {
            HOLDS.into_iter().all(|(pressed, pins)| {
                self.same_while(Held {
                    pull_ups,
                    pressed,
                    pins,
                }) == Some(true)
            })
        })
    }

    /// Whether every load and every low tell the same while the sketch and the user hold `held`.
    /// `None` when a solve fails.
    fn same_while(&self, held: Held) -> Option<bool> {
        let circuit = &self.circuit;
        let mut solver = Solver::new(&circuit.layout);
        let mut start = Iterate::initial(circuit);
        let mut chips = circuit.power_on();
        let mut cores = Actives::power_on(circuit);
        let mut first: Option<Told> = None;
        for corner in 0..1usize << (self.drawn.len() + 2) {
            let low = [corner & 1 == 1, corner & 2 == 2];
            let (extras, pins) = self.extras(held, low, corner >> 2);
            let base = Conditions {
                extras: &extras,
                ..Conditions::NOMINAL
            };
            let settled = op::settle(
                circuit,
                &mut solver,
                base,
                start,
                None,
                chips,
                &cores,
                &[],
                None,
                OP_BUDGET,
            );
            let settled = settled.ok()?;
            if first.is_some() && !settled.switched.is_empty() {
                return Some(false);
            }
            let switched = settled.switched.iter();
            switched.for_each(|&(k, switch)| cores[k].apply_gate_switch(switch));
            let x = &settled.iterate.solution;
            let at = base.at;
            let row = observe::observe(circuit, &self.columns, x, at, Side::Before).ok()?;
            let mut ratings = self.ratings.clone();
            ratings.sample(at, &row, &cores, &settled.chips);
            let findings = ratings.findings();
            let warned: BTreeSet<_> = (findings.iter())
                .flat_map(|found| found.refs().into_iter().map(|of| (found.code(), of)))
                .collect();
            let heats = warned.iter().any(|(code, _)| HEATS.contains(code));
            if heats || self.passes_a_pin(&extras[..pins], x) || self.reads_between(held, x) {
                return Some(false);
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
            (start, chips) = (settled.iterate, settled.chips);
        }
        Some(true)
    }

    /// What the circuit has besides itself with the lines `low`, and each supply whose bit of
    /// `most` is set at the most its chips draw. Then how many of those are the master's pins,
    /// from the first on.
    fn extras(&self, held: Held, low: [bool; 2], most: usize) -> (Vec<Extra>, usize) {
        let extra = |a, b, siemens, amps| Extra {
            part: None,
            a,
            b,
            siemens,
            amps,
        };
        let drives = |output: &Output, high: bool| {
            let (stage, rail) =
                [(output.low, output.gnd), (output.high, output.vcc)][usize::from(high)];
            let siemens = 1.0 / stage.resistance;
            let amps = stage.drop * siemens;
            extra(output.pin, rail, siemens, if high { amps } else { -amps })
        };
        let outputs = &self.circuit.actives[self.master].outputs;
        let mut extras = Vec::new();
        if let Some(high) = held.pins {
            extras.extend(self.pins.iter().map(|&(k, _)| drives(&outputs[k], high)));
        }
        let pins = extras.len();
        for (line, low) in self.lines.into_iter().zip(low) {
            let own = outputs.iter().filter(|output| output.pin == line);
            extras.extend(own.filter(|_| low).map(|output| drives(output, false)));
        }
        let chips = self.circuit.actives.iter().flat_map(|chip| &chip.outputs);
        for output in chips.filter(|output| held.pull_ups && self.lines.contains(&output.pin)) {
            let ohms = strongest_pull_up(output);
            extras.extend(ohms.map(|ohms| extra(output.pin, output.vcc, 1.0 / ohms, 0.0)));
        }
        for (k, &([vcc, gnd], drawn)) in self.drawn.iter().enumerate() {
            let most = most >> k & 1;
            extras.push(extra(vcc, gnd, drawn[most], [0.0, drawn[2]][most]));
        }
        let netlist = &self.circuit.netlist;
        for (_, part) in netlist.parts() {
            let (pins, siemens) = match &part.model {
                Model::Switch(switch) => {
                    let siemens = |contact| 1.0 / switch.resistance(contact).si.get();
                    let now = Side::Before.read(&switch.schedule, Conditions::NOMINAL.at);
                    let to = [Contact::Open, Contact::Closed][usize::from(held.pressed)];
                    (switch.pins, siemens(to) - siemens(*now))
                }
                // One behind a resistor may still be empty.
                Model::Capacitor(c) if !c.pins.iter().any(|&net| charges(netlist, net)) => {
                    (c.pins, if held.pressed { 1.0 } else { 0.0 })
                }
                _ => continue,
            };
            extras.push(extra(pins[0], pins[1], siemens, 0.0));
        }
        (extras, pins)
    }

    /// Whether one of the master's pins, driven as `pins` says, passes more than it may in `x`, or
    /// all of them more than its supply pins may. One against a source is the user's own mistake.
    fn passes_a_pin(&self, pins: &[Extra], x: &crate::mna::Solution) -> bool {
        let id = self.circuit.actives[self.master].part;
        let rated = match id.map(|id| &self.circuit.netlist.part(id).model) {
            Some(Model::Chip(model)) => crate::chip::pin_ratings(model),
            _ => None,
        };
        let Some(rated) = rated else { return false };
        let mut all = 0.0;
        for (&(k, sent), pin) in self.pins.iter().zip(pins) {
            // From the pin into the chip.
            let amps = pin.current(x);
            all += amps.abs();
            let limit = match &rated.pin_current {
                Some(PinCurrent::Each(most)) => Some(most),
                Some(PinCurrent::Ways(ways)) => ways[k][usize::from(amps > 0.0)].as_ref(),
                None => None,
            };
            if !sent && limit.is_some_and(|most| amps.abs() > most.si.get()) {
                return true;
            }
        }
        rated.supply_current.is_some_and(|most| all > most.si.get())
    }

    /// Whether a logic input off the bus sits between the levels its sheet guarantees in `x`.
    fn reads_between(&self, held: Held, x: &crate::mna::Solution) -> bool {
        let chips = self.circuit.netlist.parts();
        let chips = chips.filter_map(|(_, part)| match &part.model {
            Model::Chip(chip) => Some(chip),
            _ => None,
        });
        let outputs = &self.circuit.actives[self.master].outputs;
        // Nothing but leakage may hold one while the master's pin on it is off.
        let loose = |net| held.pins.is_none() && outputs.iter().any(|output| output.pin == net);
        chips.flat_map(crate::chip::input_bands).any(|band| {
            let volts = |net| x.voltage(net) - x.voltage(band.gnd);
            let [low, high, ..] = band.volts_at(volts(band.vcc));
            let at = volts(band.net);
            !self.lines.contains(&band.net) && !loose(band.net) && at > low && at < high
        })
    }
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
