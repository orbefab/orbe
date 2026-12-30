//! Pins that act on a net nothing drives, as `net.undriven` says.
//!
//! An off pin leaks to its chip's supply and ground, so a net it alone sits on always solves to
//! some level, and `net.floating` never names it. The level is whatever the leakage of the model
//! leaves, and a bench shows another. Whether a pin is off is known only while the firmware runs,
//! so each accepted step checks the nets that something acts on.

use std::collections::VecDeque;

use orbe_model::{Drive, Shifted, Time};

use crate::active::{self, Actives, Core};
use crate::chip::Relay;
use crate::diagnostic::{Diagnostic, UndrivenNet, UndrivenRule};
use crate::finite::Finite;
use crate::inputs::{Drivers, Moment};
use crate::mna::Node;
use crate::name::{Name, Quantity, Ref};
use crate::netlist::{Chip, Model, NetId, Netlist, PartId};
use crate::newton::Circuit;
use crate::observe::Columns;

/// How long nothing drives a net before a gate on it or an analog read of it counts, 1 ms. A
/// sketch that turns a pin round, or measures a pad's charge, leaves it for microseconds.
const HOLD_PS: u64 = 1_000_000_000;

/// V. A MOSFET with less than this across it, and [`IDLE_A`] through it, has no load to switch.
const IDLE_V: f64 = 0.5;

/// A.
const IDLE_A: f64 = 1e-3;

/// A. A MOSFET that never carries more than this, two LEDs' worth, warns to check on the bench.
const LIGHT_A: f64 = 40e-3;

/// A net some pin acts on.
#[derive(Clone)]
struct Net {
    net: NetId,
    /// A gate's own source. A part that joins the two holds the gate, with ground joined or not.
    source: Option<NetId>,
    col: usize,
    /// When nothing last came to drive it, while nothing does.
    since: Option<Time>,
    /// The stretch under way at the last step sampled.
    now: Option<Stretch>,
}

/// A stretch nothing drove a net for.
#[derive(Clone, Copy)]
struct Stretch {
    since: Time,
    over_ps: u64,
    volts: f64,
}

#[derive(Clone)]
struct Gate {
    net: usize,
    pin: Ref,
    drain: usize,
    source: usize,
    current: usize,
    /// A capacitor on the net holds its level.
    held: bool,
    /// Whether the transistor had a load at any step of the stretch under way.
    loaded: bool,
    longest: Option<Stretch>,
    peak: f64,
}

/// A shift register and its data pin. The part counts each bit it takes, from an edge on its
/// clock or from a record, and here each new one is held against what drove the pin.
#[derive(Clone)]
struct Clocked {
    net: usize,
    active: usize,
    pin: Ref,
    clock: Ref,
    /// Each microcontroller output that can drive the clock, as its active slot and its index.
    drivers: Vec<(usize, usize)>,
    /// Whether a sketch had driven the clock since its chip's last reset, at the last step.
    sent: bool,
    /// How many of the last bits it takes it acts on when it latches.
    acts_on: u64,
    seen: Shifted,
    /// The bits among those that came from an undriven pin, oldest first.
    undriven: VecDeque<Bit>,
}

/// A bit a shift register took from a pin nothing drove.
#[derive(Clone, Copy)]
struct Bit {
    /// Its place in the count of the bits the register took, from 1.
    n: u64,
    at: Time,
    stretch: Stretch,
}

/// An analog pin an MCU measures, or measures against.
#[derive(Clone)]
struct Analog {
    rule: UndrivenRule,
    net: usize,
    active: usize,
    sample: usize,
    pin: Ref,
}

/// One accepted step, as [`Undriven::sample`] reads it.
#[derive(Clone, Copy)]
pub(crate) struct Step<'a> {
    /// The accepted step before it.
    pub(crate) from: Time,
    /// Its own time, with the drives and the contacts it was solved with.
    pub(crate) now: Moment<'a>,
    pub(crate) row: &'a [Finite],
    pub(crate) circuit: &'a Circuit,
    pub(crate) actives: &'a Actives,
}

impl Step<'_> {
    /// Whether active chip `k` has no power.
    fn released(&self, k: usize) -> bool {
        self.circuit.released(self.now.chips, k)
    }
}

#[derive(Clone, Default)]
pub(crate) struct Undriven {
    nets: Vec<Net>,
    gates: Vec<Gate>,
    clocked: Vec<Clocked>,
    analog: Vec<Analog>,
    /// Each output's drive and pull-down and each chip's power, then each contact, that `nets`
    /// were last found with.
    key: Vec<(Drive, bool)>,
    found: Vec<Diagnostic>,
}

impl Undriven {
    pub(crate) fn new(
        netlist: &Netlist,
        actives: &[active::Chip],
        drivers: &Drivers,
        columns: &Columns,
    ) -> Undriven {
        let mut undriven = Undriven::default();
        let floating: Vec<Ref> = crate::topology::floating_nets(netlist)
            .iter()
            .flat_map(Diagnostic::refs)
            .collect();
        let mut watch = |net: NetId, source: Option<NetId>| {
            let named = Ref::Net(netlist.net_name(net).clone());
            if drivers.always_held(net, source) || floating.contains(&named) {
                return None;
            }
            let nets = &mut undriven.nets;
            let same = |n: &Net| n.net == net && n.source == source;
            Some(nets.iter().position(same).unwrap_or_else(|| {
                nets.push(Net {
                    net,
                    source,
                    col: columns.net(net),
                    since: None,
                    now: None,
                });
                nets.len() - 1
            }))
        };
        let pin = |id: PartId, k: usize| {
            let part = netlist.part(id);
            let name = Name::new(part.model.pin_names()[k]).expect("a pin name");
            Ref::Pin(part.name.clone(), name)
        };
        for (id, part) in netlist.parts() {
            let (Model::Nmos(_) | Model::Pmos(_)) = &part.model else {
                continue;
            };
            let [drain, gate, source] = *part.model.pins() else {
                unreachable!("a MOSFET has three pins");
            };
            let Some(net) = watch(gate, Some(source)) else {
                continue;
            };
            let held = netlist.parts().any(|(_, other)| {
                matches!(other.model, Model::Capacitor(_)) && other.model.pins().contains(&gate)
            });
            undriven.gates.push(Gate {
                net,
                pin: pin(id, 1),
                drain: columns.net(drain),
                source: columns.net(source),
                current: columns
                    .index(&Ref::Quantity(part.name.clone(), Quantity::Id))
                    .expect("a MOSFET has a drain current"),
                held,
                loaded: false,
                longest: None,
                peak: 0.0,
            });
        }
        for (active, chip) in actives.iter().enumerate() {
            let Some(id) = chip.part else { continue };
            let model = &netlist.part(id).model;
            let named = |name: &str| {
                let names = model.pin_names();
                names.iter().position(|&n| n == name).expect("its own pin")
            };
            let shifts = match model {
                Model::Chip(Chip::Hc595(_)) => Some((["SER", "SRCLK"], 8)),
                // The top 4 of its 16 bits are "don't care" (MAX7219 datasheet, Table 1).
                Model::Chip(Chip::Max7219(_)) => Some((["DIN", "CLK"], 12)),
                _ => None,
            };
            if let Some((pins, acts_on)) = shifts {
                let [data, clock] = pins.map(named);
                if let Some(net) = watch(model.pins()[data], None) {
                    undriven.clocked.push(Clocked {
                        net,
                        active,
                        pin: pin(id, data),
                        clock: pin(id, clock),
                        drivers: clock_drivers(netlist, actives, model.pins()[clock]),
                        sent: false,
                        acts_on,
                        seen: Shifted::default(),
                        undriven: VecDeque::new(),
                    });
                }
            }
            if let Core::Mcu(_) = chip.core {
                for (sample, signal) in chip.samples.iter().enumerate() {
                    let Some(&(node, _)) = signal.terms.first() else {
                        continue;
                    };
                    let mut pins = model.pins().iter().enumerate();
                    let Some((k, &net)) = pins.find(|&(_, &net)| Node::from(net) == node) else {
                        continue;
                    };
                    if let Some(net) = watch(net, None) {
                        undriven.analog.push(Analog {
                            rule: match model.pin_names()[k] {
                                "AREF" => UndrivenRule::AnalogReference,
                                _ => UndrivenRule::AnalogRead,
                            },
                            net,
                            active,
                            sample,
                            pin: pin(id, k),
                        });
                    }
                }
            }
            if let Model::Chip(Chip::Hx711(_)) = model {
                for (sample, signal) in chip.samples.iter().take(4).enumerate() {
                    let Some(&(node, _)) = signal.terms.first() else {
                        continue;
                    };
                    let mut pins = model.pins().iter().enumerate();
                    let Some((k, &net)) = pins.find(|&(_, &net)| Node::from(net) == node) else {
                        continue;
                    };
                    let (target_id, target_pin, target_net) =
                        behind_resistor(netlist, id, net).unwrap_or((id, k, net));
                    if let Some(net) = watch(target_net, None) {
                        undriven.analog.push(Analog {
                            rule: UndrivenRule::AnalogInput,
                            net,
                            active,
                            sample,
                            pin: pin(target_id, target_pin),
                        });
                    }
                }
            }
        }
        undriven
    }

    /// Whether the drives and contacts `nets` were last found with changed, keeping the new ones.
    fn changed(&mut self, step: &Step<'_>) -> bool {
        let now = &step.now;
        let chips = now.actives.iter().zip(now.cores).enumerate();
        let drives = chips.flat_map(|(k, (chip, core))| {
            let released = (step.released(k), Drive::Off);
            let outputs = chip.outputs.iter().zip(core.drive()).enumerate();
            outputs
                .map(move |(n, (out, &drive))| {
                    (drive, out.pull_down.is_some() && core.pulls_down(n))
                })
                .chain([(released.1, released.0)])
        });
        let contacts = (step.circuit.drivers.closed(*now)).map(|closed| (Drive::Off, closed));
        let mut changed = false;
        for (n, now) in drives.chain(contacts).enumerate() {
            match self.key.get_mut(n) {
                Some(kept) if *kept == now => {}
                Some(kept) => {
                    *kept = now;
                    changed = true;
                }
                None => {
                    self.key.push(now);
                    changed = true;
                }
            }
        }
        changed
    }

    /// Follows the nets and the gates on them through one step.
    fn follow(&mut self, step: &Step<'_>) {
        if self.changed(step) {
            let driven = step.circuit.drivers.held(
                &step.now,
                |k| step.released(k),
                self.nets.iter().map(|net| (net.net, net.source)),
            );
            for (net, driven) in self.nets.iter_mut().zip(driven) {
                net.since = match net.since {
                    _ if driven => None,
                    None => Some(step.from),
                    since => since,
                };
            }
        }
        let volts = |col: usize| step.row[col].get();
        for net in &mut self.nets {
            net.now = net.since.map(|since| Stretch {
                since,
                over_ps: step.now.at.as_ps() - since.as_ps(),
                volts: volts(net.col),
            });
        }
        let nets = &self.nets;
        for gate in &mut self.gates {
            let amps = volts(gate.current).abs();
            gate.peak = gate.peak.max(amps);
            let Some(now) = nets[gate.net].now else {
                gate.loaded = false;
                continue;
            };
            gate.loaded |=
                amps >= IDLE_A || (volts(gate.drain) - volts(gate.source)).abs() >= IDLE_V;
            let longest = gate.longest.is_none_or(|best| now.over_ps > best.over_ps);
            if gate.loaded && longest && now.over_ps >= HOLD_PS {
                gate.longest = Some(now);
            }
        }
    }

    /// Checks one accepted step.
    pub(crate) fn sample(&mut self, step: &Step<'_>) {
        if self.nets.is_empty() {
            return;
        }
        self.follow(step);
        let nets = &self.nets;
        let mut n = 0;
        while n < self.analog.len() {
            let analog = &self.analog[n];
            let now = nets[analog.net].now.filter(|now| now.over_ps >= HOLD_PS);
            let read = now.filter(|_| {
                step.actives.sampling(analog.active, step.now.at) >> analog.sample & 1 == 1
            });
            let Some(now) = read else {
                n += 1;
                continue;
            };
            let analog = self.analog.remove(n);
            self.found
                .push(Diagnostic::NetUndriven(Box::new(UndrivenNet {
                    rule: analog.rule,
                    pin: analog.pin,
                    net: named(step.now.netlist, nets[analog.net].net),
                    at: step.now.at,
                    over_ps: now.over_ps,
                    volts: now.volts,
                    amps: None,
                    clock: None,
                })));
        }
    }

    /// Takes the bits each register took at `at`, the time of the last step sampled, once
    /// `cores` have taken what landed there. Its data pin stood through them as that step was
    /// solved, since a chip that sends bits as records ends one at each drive change. A bit
    /// counts once a sketch has driven the clock since its chip's last reset, so what a
    /// bootloader blinks on the clock after a reset counts no more than at power-on. A record the
    /// reset cut lands with it, and its bits are the sketch's from before.
    pub(crate) fn clock(&mut self, at: Time, netlist: &Netlist, cores: &[Core]) {
        let mut n = 0;
        while n < self.clocked.len() {
            let clocked = &mut self.clocked[n];
            let driven = |&(k, output): &(usize, usize)| match &cores[k] {
                Core::Mcu(mcu) => mcu.drove_since_reset(output),
                _ => false,
            };
            let sends = clocked.drivers.is_empty() || clocked.drivers.iter().any(driven);
            let sent = std::mem::replace(&mut clocked.sent, sends) || sends;
            let now = cores[clocked.active].shifted().expect("a shift register");
            let was = std::mem::replace(&mut clocked.seen, now);
            if now == was {
                n += 1;
                continue;
            }
            if let Some(stretch) = self.nets[clocked.net].now.filter(|_| sent) {
                let oldest = was.bits.max(now.bits.saturating_sub(clocked.acts_on));
                clocked
                    .undriven
                    .extend((oldest + 1..=now.bits).map(|n| Bit { n, at, stretch }));
            }
            let latched = (now.latched != was.latched).then(|| {
                let from = now.latched.saturating_sub(clocked.acts_on);
                let held = from.max(now.cleared) + 1..=now.latched;
                (clocked.undriven.iter().copied()).find(|bit| held.contains(&bit.n))
            });
            let Some(bit) = latched.flatten() else {
                let gone = (now.bits.saturating_sub(clocked.acts_on)).max(now.cleared);
                clocked.undriven.retain(|bit| bit.n > gone);
                n += 1;
                continue;
            };
            let clocked = self.clocked.remove(n);
            self.found
                .push(Diagnostic::NetUndriven(Box::new(UndrivenNet {
                    rule: UndrivenRule::ClockedInput,
                    pin: clocked.pin,
                    net: named(netlist, self.nets[clocked.net].net),
                    at: bit.at,
                    over_ps: bit.stretch.over_ps,
                    volts: bit.stretch.volts,
                    amps: None,
                    clock: Some(clocked.clock),
                })));
        }
    }

    /// The warnings through the last step sampled.
    pub(crate) fn findings(&self, netlist: &Netlist) -> Vec<Diagnostic> {
        self.found
            .iter()
            .cloned()
            .chain(self.gates(netlist))
            .collect()
    }

    /// Each gate's warning through `step`, which is after the last step sampled and is not
    /// kept.
    pub(crate) fn gates_through(&self, step: &Step<'_>) -> Vec<Diagnostic> {
        if self.gates.is_empty() {
            return Vec::new();
        }
        let mut through = Undriven {
            nets: self.nets.clone(),
            gates: self.gates.clone(),
            key: self.key.clone(),
            ..Undriven::default()
        };
        through.follow(step);
        through.gates(step.now.netlist).collect()
    }

    fn gates(&self, netlist: &Netlist) -> impl Iterator<Item = Diagnostic> {
        self.gates.iter().filter_map(|gate| {
            let stretch = gate.longest?;
            let light = gate.held || gate.peak <= LIGHT_A;
            Some(Diagnostic::NetUndriven(Box::new(UndrivenNet {
                rule: if light {
                    UndrivenRule::GateLightLoad
                } else {
                    UndrivenRule::Gate
                },
                pin: gate.pin.clone(),
                net: named(netlist, self.nets[gate.net].net),
                at: stretch.since,
                over_ps: stretch.over_ps,
                volts: stretch.volts,
                amps: Some(gate.peak),
                clock: None,
            })))
        })
    }
}

/// Each microcontroller output that can drive `clock`: on its net, or behind parts that pass or
/// switch it, such as a resistor, a transistor or a buffer. The walk stops at the rails.
fn clock_drivers(netlist: &Netlist, actives: &[active::Chip], clock: NetId) -> Vec<(usize, usize)> {
    let mut rail: Vec<bool> = netlist.nets().map(|(id, _)| id.is_ground()).collect();
    for (_, part) in netlist.parts() {
        if let Model::VoltageSource(_) | Model::CurrentSource(_) = &part.model {
            for net in part.model.pins() {
                rail[net.index()] = true;
            }
        }
    }
    for out in actives.iter().flat_map(|chip| &chip.outputs) {
        rail[out.vcc.index()] = true;
        rail[out.gnd.index()] = true;
    }
    let mut found = Vec::new();
    let mut nets = vec![clock];
    let mut next = 0;
    while let Some(&net) = nets.get(next) {
        next += 1;
        if rail[net.index()] {
            continue;
        }
        let mut reach = |more: &[NetId]| {
            for &net in more {
                if !nets.contains(&net) {
                    nets.push(net);
                }
            }
        };
        for (k, chip) in actives.iter().enumerate() {
            let drives = |out: &active::Output| out.pin == net;
            match (&chip.core, chip.part) {
                (Core::Mcu(_), _) => found.extend(
                    (chip.outputs.iter().enumerate())
                        .filter(|(_, out)| drives(out))
                        .map(|(n, _)| (k, n)),
                ),
                (_, Some(id)) if chip.outputs.iter().any(drives) => {
                    reach(netlist.part(id).model.pins());
                }
                _ => {}
            }
        }
        for (_, part) in netlist.parts() {
            let pins = part.model.pins();
            let passes = match &part.model {
                Model::Chip(_) | Model::HBridge(_) | Model::Capacitor(_) => continue,
                // Its coil passes nothing to its contacts.
                Model::Relay(_) => &pins[Relay::COM..],
                _ => pins,
            };
            if passes.contains(&net) {
                reach(passes);
            }
        }
    }
    found
}

fn named(netlist: &Netlist, net: NetId) -> Ref {
    Ref::Net(netlist.net_name(net).clone())
}

/// If `net` connects `chip_id` (and at most capacitors) to a single series resistor whose other
/// end sits on another net, returns that resistor's outer pin and net. A module's input resistor
/// then lets the warning name the module's own pin rather than the chip pin behind it.
fn behind_resistor(
    netlist: &Netlist,
    chip_id: PartId,
    net: NetId,
) -> Option<(PartId, usize, NetId)> {
    let mut found = None;
    for (other, part) in netlist.parts() {
        if other == chip_id || matches!(part.model, Model::Capacitor(_)) {
            continue;
        }
        if !part.model.pins().contains(&net) {
            continue;
        }
        let Model::Resistor(res) = &part.model else {
            return None;
        };
        if found.is_some() || res.pins[0] == res.pins[1] {
            return None;
        }
        let (end, outer) = if res.pins[0] == net {
            (1, res.pins[1])
        } else {
            (0, res.pins[0])
        };
        found = Some((other, end, outer));
    }
    found
}
