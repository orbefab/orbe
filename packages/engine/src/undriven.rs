//! Pins that act on a net nothing drives, as `net.undriven` says.
//!
//! An off pin leaks to its chip's supply and ground, so a net it alone sits on always solves to
//! some level, and `net.floating` never names it. The level is whatever the leakage of the model
//! leaves, and a bench shows another. Whether a pin is off is known only while the firmware runs,
//! so each accepted step checks the nets that something acts on.

use orbe_model::{Drive, Time};

use crate::active::{self, Core};
use crate::diagnostic::{Diagnostic, UndrivenNet, UndrivenRule};
use crate::finite::Finite;
use crate::inputs::Drivers;
use crate::mna::Node;
use crate::name::{Name, Quantity, Ref};
use crate::netlist::{Chip, Model, NetId, Netlist, PartId};
use crate::observe::Columns;
use crate::watch::Levels;

/// How long nothing drives a net before a gate on it or an analog read of it counts, 1 ms. A
/// sketch that turns a pin round, or measures a pad's charge, leaves it for microseconds.
const HOLD_PS: u64 = 1_000_000_000;

/// V. A MOSFET with less than this across it, and [`IDLE_A`] through it, has no load to switch.
const IDLE_V: f64 = 0.5;

/// A.
const IDLE_A: f64 = 1e-3;

/// A. A MOSFET that never carries more than this, two LEDs' worth, warns to check on the bench.
const LIGHT_A: f64 = 40e-3;

/// The most bits a clocked part here shifts before it latches.
const BITS: u32 = 16;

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

/// A shift register's data pin, and the watches its clock's and its latch's levels are on.
#[derive(Clone)]
struct Clocked {
    net: usize,
    active: usize,
    pin: Ref,
    clock: Ref,
    watches: [usize; 2],
    /// The levels of the clock and the latch, as last seen.
    seen: [bool; 2],
    /// The bits its register holds, before it latches, that came from an undriven pin.
    bits: u32,
    /// The register's own length, as a mask.
    register: u32,
    /// The first bit from an undriven pin that `bits` may still hold.
    first: Option<(Time, Stretch)>,
}

/// An analog pin an MCU measures.
#[derive(Clone)]
struct Analog {
    net: usize,
    active: usize,
    sample: usize,
    pin: Ref,
}

/// One accepted step, as [`Undriven::sample`] reads it.
pub(crate) struct Step<'a> {
    /// The accepted step before it, and its own time.
    pub(crate) from: Time,
    pub(crate) at: Time,
    pub(crate) row: &'a [Finite],
    pub(crate) netlist: &'a Netlist,
    pub(crate) actives: &'a [active::Chip],
    pub(crate) drivers: &'a Drivers,
    pub(crate) cores: &'a [Core],
    /// Whether active chip `k` has no power.
    pub(crate) released: &'a dyn Fn(usize) -> bool,
    /// The samples active chip `k`'s firmware reads at `at`, one bit each.
    pub(crate) sampling: &'a dyn Fn(usize) -> u32,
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
                Model::Chip(Chip::Hc595(_)) => Some((["SER", "SRCLK", "RCLK"], 8)),
                Model::Chip(Chip::Max7219(_)) => Some((["DIN", "CLK", "LOAD"], 16)),
                _ => None,
            };
            if let Some((pins, bits)) = shifts {
                debug_assert!(bits <= BITS);
                let [data, clock, latch] = pins;
                let watches = [clock, latch].map(|name| {
                    let on = chip.signals.iter().find(|(signal, _)| *signal == name);
                    on.expect("each of its inputs is a signal").1
                });
                let [data, clock] = [data, clock].map(named);
                if let Some(net) = watch(model.pins()[data], None) {
                    undriven.clocked.push(Clocked {
                        net,
                        active,
                        pin: pin(id, data),
                        clock: pin(id, clock),
                        watches,
                        seen: [true; 2],
                        bits: 0,
                        register: (1 << bits) - 1,
                        first: None,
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
                            net,
                            active,
                            sample,
                            pin: pin(id, k),
                        });
                    }
                }
            }
        }
        undriven
    }

    /// Whether the drives and contacts `nets` were last found with changed, keeping the new ones.
    fn changed(&mut self, step: &Step<'_>) -> bool {
        let chips = step.actives.iter().zip(step.cores).enumerate();
        let drives = chips.flat_map(|(k, (chip, core))| {
            let released = ((step.released)(k), Drive::Off);
            let outputs = chip.outputs.iter().zip(core.drive()).enumerate();
            outputs
                .map(move |(n, (out, &drive))| {
                    (drive, out.pull_down.is_some() && core.pulls_down(n))
                })
                .chain([(released.1, released.0)])
        });
        let contacts = (0..)
            .map_while(|k| step.drivers.closed(k, step.netlist, step.at))
            .map(|closed| (Drive::Off, closed));
        let mut changed = false;
        let mut n = 0;
        for now in drives.chain(contacts) {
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
            n += 1;
        }
        changed
    }

    /// Checks one accepted step, solved with the drives `step.cores` hold.
    pub(crate) fn sample(&mut self, step: &Step<'_>) {
        if self.nets.is_empty() {
            return;
        }
        if self.changed(step) {
            let driven = step.drivers.held(
                step.at,
                step.netlist,
                step.actives,
                step.cores,
                step.released,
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
                over_ps: step.at.as_ps() - since.as_ps(),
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
        let mut n = 0;
        while n < self.analog.len() {
            let analog = &self.analog[n];
            let now = nets[analog.net].now.filter(|now| now.over_ps >= HOLD_PS);
            let read = now.filter(|_| (step.sampling)(analog.active) >> analog.sample & 1 == 1);
            let Some(now) = read else {
                n += 1;
                continue;
            };
            let analog = self.analog.remove(n);
            self.found
                .push(Diagnostic::NetUndriven(Box::new(UndrivenNet {
                    rule: UndrivenRule::AnalogRead,
                    pin: analog.pin,
                    net: named(step.netlist, nets[analog.net].net),
                    at: step.at,
                    over_ps: now.over_ps,
                    volts: now.volts,
                    amps: None,
                    clock: None,
                })));
        }
    }

    /// Shifts each register whose clock rose at `at`, the time of the last step sampled, by
    /// `levels`, which hold what the drives changed at `at` made of them. The bit is what its data
    /// pin stood at before that. `started` says whether every chip runs its sketch.
    pub(crate) fn clock(
        &mut self,
        at: Time,
        netlist: &Netlist,
        levels: &Levels,
        watches: impl Fn(usize) -> std::ops::Range<usize>,
        started: impl Fn() -> bool,
    ) {
        let mut n = 0;
        while n < self.clocked.len() {
            let clocked = &mut self.clocked[n];
            let now = levels.of(watches(clocked.active));
            let now = clocked.watches.map(|watch| now[watch]);
            let [shifts, latches] = [0, 1].map(|k| now[k] && !clocked.seen[k]);
            clocked.seen = now;
            if shifts {
                let bit = self.nets[clocked.net].now.filter(|_| started());
                clocked.bits = (clocked.bits << 1 | u32::from(bit.is_some())) & clocked.register;
                match bit {
                    Some(bit) => {
                        clocked.first.get_or_insert((at, bit));
                    }
                    None if clocked.bits == 0 => clocked.first = None,
                    None => {}
                }
            }
            let Some((at, bit)) = clocked.first.filter(|_| latches) else {
                n += 1;
                continue;
            };
            let clocked = self.clocked.remove(n);
            self.found
                .push(Diagnostic::NetUndriven(Box::new(UndrivenNet {
                    rule: UndrivenRule::ClockedInput,
                    pin: clocked.pin,
                    net: named(netlist, self.nets[clocked.net].net),
                    at,
                    over_ps: bit.over_ps,
                    volts: bit.volts,
                    amps: None,
                    clock: Some(clocked.clock),
                })));
        }
    }

    /// The warnings through the last step sampled.
    pub(crate) fn findings(&self, netlist: &Netlist) -> Vec<Diagnostic> {
        let gates = self.gates.iter().filter_map(|gate| {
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
        });
        self.found.iter().cloned().chain(gates).collect()
    }
}

fn named(netlist: &Netlist, net: NetId) -> Ref {
    Ref::Net(netlist.net_name(net).clone())
}
