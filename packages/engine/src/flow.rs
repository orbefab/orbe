//! The current at a part's pins, read from the solved circuit.
//!
//! A solve balances the currents that every part's stamp takes from each net. So one part's own
//! stamp, evaluated at the solution, is the current that enters it from each net. That holds for
//! every kind, a chip's outputs included, and needs nothing from the kind. A chip's own diode from
//! its ground to its supply is the circuit's, so a chip's share of it is added. A reader names sums of
//! those currents, and each accepted step adds to their integrals. It only reads what the run
//! solved, and a session that follows nothing does none of it.

mod lows;

use std::collections::{BTreeMap, BTreeSet};

use orbe_model::Time;

use crate::active::route::NetLines;
use crate::active::{self, Chip};
use crate::curve::Averaged;
use crate::element;
use crate::mna::{Node, Parallel, Probe, Solution, Stamp, System};
use crate::name::Name;
use crate::netlist::{Conduction, Model, NetId, Netlist, PartId};
use crate::newton::{Circuit, Conditions, Iterate};
use crate::package_diode::{self, PackageDiode};

use lows::Lows;

/// The current that enters `part` from `net`, times `sign`.
#[derive(Clone, Debug, PartialEq)]
pub struct Entering {
    pub part: Name,
    pub net: Name,
    pub sign: f64,
}

/// One followed sum: its current now, and its integrals since the session began following.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Followed {
    /// Ampere.
    pub now: f64,
    /// Ampere picoseconds.
    pub integral: f64,
    /// Ampere squared picoseconds.
    pub square: f64,
}

/// What [`crate::Session::followed`] reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Following {
    /// The accepted step the integrals begin at.
    pub from: Time,
    /// The accepted step the integrals reach.
    pub at: Time,
    /// Each sum, in the order `follow` named them.
    pub sums: Vec<Followed>,
    /// Each net a record has passed on so far, on the sender's side of a resistor and on the
    /// taker's. The pins there make no edges, so the circuit has none of the current the edges
    /// would take. The sums hold what the lows of an I2C bus take, as [`lows`] says.
    pub passed: Vec<Name>,
}

/// A part whose stamp the followed sums read, with the row its nets' currents start at.
struct Read {
    part: PartId,
    /// The active chip the part is, by slot.
    active: Option<usize>,
    /// The diodes from its ground to its supply, each with the share of its current that is this
    /// chip's. No part's stamp has them.
    diodes: Vec<(PackageDiode, f64)>,
    nets: Vec<NetId>,
    start: usize,
}

pub(crate) struct Flow {
    reads: Vec<Read>,
    /// Each sum, as `(index in values, sign)`.
    sums: Vec<Vec<(usize, f64)>>,
    /// On no pattern, so it keeps each term a stamp adds.
    system: System,
    by_net: Vec<f64>,
    values: Vec<f64>,
    lines: NetLines,
    /// The nets of the pins that take records.
    takers: BTreeSet<NetId>,
    from: Time,
    /// The step the integrals reach.
    at: Time,
    /// Each sum just after `at`.
    left: Vec<f64>,
    /// Whether `left` is the sum at `at`, and not the stand-in read from the next landing when
    /// following started.
    left_known: bool,
    /// The sums before `at`.
    averaged: Averaged<f64>,
    lows: Lows,
    out: Vec<Followed>,
}

/// What enters part `id` at each of its pins, by pin name. `None` at a pin whose net it meets
/// again at another pin that its current may pass too, so only the two together are known.
///
/// The current that enters a part over pins no path joins to its others leaves it over them
/// too. So a relay's `com`, on one net with its coil, takes what leaves at `no` and `nc`.
pub(crate) fn at_pins(circuit: &Circuit, id: PartId) -> Vec<(&'static str, Option<Vec<Entering>>)> {
    let part = circuit.netlist.part(id);
    let (model, nets, names) = (&part.model, part.model.pins(), part.model.pin_names());
    let contacts = match model.conduction() {
        Conduction::Contacts(pairs) => pairs,
        _ if matches!(model, Model::Potentiometer(_) | Model::LoadCell(_)) => model.dc_paths(),
        _ => &[],
    };
    // Between two pins on one net a contact or a resistor passes nothing.
    let idle = |&(a, b): &(usize, usize)| {
        nets[a] == nets[b] && [(a, b), (b, a)].iter().any(|pair| contacts.contains(pair))
    };
    let paths: Vec<(usize, usize)> = (model.dc_paths().iter().copied())
        .filter(|path| !idle(path))
        .collect();
    let on_path = |k: usize| paths.iter().any(|&(a, b)| k == a || k == b);
    let active = circuit.actives.iter().find(|chip| chip.part == Some(id));
    // An active chip stamps its supply and its outputs, and no path says so of its supply. A
    // pin with a gate's or a capacitor's charge has no path either.
    let whole = active.is_some() || !element::Device::charges(model).is_empty();
    let takes: Vec<bool> = (0..nets.len())
        .map(|k| {
            let input = active.is_some_and(|c| c.signals.iter().any(|&(name, _)| name == names[k]));
            on_path(k) || whole && !input
        })
        .collect();
    let mut group: Vec<usize> = (0..nets.len()).map(|k| if whole { 0 } else { k }).collect();
    for &(a, b) in &paths {
        let (to, from) = (group[a], group[b]);
        group
            .iter_mut()
            .filter(|g| **g == from)
            .for_each(|g| *g = to);
    }
    let others = |k: usize| (0..nets.len()).filter(move |&j| j != k);
    let entering = |net: NetId, sign: f64| Entering {
        part: part.name.clone(),
        net: circuit.netlist.net_name(net).clone(),
        sign,
    };
    let at = |k: usize| -> Option<Vec<Entering>> {
        let meets = |j: usize| takes[j] && nets[j] == nets[k];
        let alone_there = others(k).all(|j| nets[j] != nets[k]);
        if alone_there || takes[k] && !others(k).any(meets) {
            return Some(vec![entering(nets[k], 1.0)]);
        }
        if !takes[k] {
            return Some(Vec::new());
        }
        let ours = |j: usize| takes[j] && group[j] == group[k];
        let rest: BTreeSet<NetId> = others(k).filter(|&j| ours(j)).map(|j| nets[j]).collect();
        let alone = |net: &NetId| (0..nets.len()).all(|j| nets[j] != *net || !takes[j] || ours(j));
        (!rest.contains(&nets[k]) && rest.iter().all(alone))
            .then(|| rest.iter().map(|&net| entering(net, -1.0)).collect())
    };
    names
        .iter()
        .enumerate()
        .map(|(k, &name)| (name, at(k)))
        .collect()
}

fn net_id(netlist: &Netlist, name: &Name) -> Option<NetId> {
    netlist
        .nets()
        .find(|(_, net)| *net == name)
        .map(|(id, _)| id)
}

/// The nets of the pins `chip` takes records on.
fn takers(netlist: &Netlist, chip: &Chip) -> Vec<NetId> {
    let takes = &chip.takes;
    let mut nets: Vec<NetId> = takes.pulses.into_iter().collect();
    if let Some(i2c) = takes.i2c {
        nets.extend([i2c.scl, i2c.sda]);
    }
    if let (Some(pins), Some(part)) = (takes.spi.and_then(|spi| spi.pins), chip.part) {
        let on = netlist.part(part).model.pins();
        nets.extend(pins.iter().filter_map(|&pin| on.get(pin)));
    }
    nets
}

impl Flow {
    /// Follows `sums` from the accepted step at `at`. `None` when one names a part or a net the
    /// circuit lacks.
    pub(crate) fn new(circuit: &Circuit, at: Time, sums: &[Vec<Entering>]) -> Option<Flow> {
        let netlist = &circuit.netlist;
        let mut wanted: Vec<(PartId, Vec<NetId>)> = Vec::new();
        for term in sums.iter().flatten() {
            let (part, net) = (netlist.part_id(&term.part)?, net_id(netlist, &term.net)?);
            match wanted.iter_mut().find(|(id, _)| *id == part) {
                Some((_, nets)) if nets.contains(&net) => {}
                Some((_, nets)) => nets.push(net),
                None => wanted.push((part, vec![net])),
            }
        }
        // The circuit has one diode for the chips on one supply and ground, and they are alike.
        let mut chips: BTreeMap<PackageDiode, u32> = BTreeMap::new();
        for diode in (netlist.parts()).flat_map(|(_, part)| package_diode::on(&part.model)) {
            *chips.entry(diode).or_default() += 1;
        }
        let mut start = 0;
        let reads: Vec<Read> = wanted
            .into_iter()
            .map(|(part, nets)| {
                let read = Read {
                    part,
                    active: circuit
                        .actives
                        .iter()
                        .position(|chip| chip.part == Some(part)),
                    diodes: (package_diode::on(&netlist.part(part).model).into_iter())
                        .map(|diode| (diode, 1.0 / f64::from(chips[&diode])))
                        .collect(),
                    start,
                    nets,
                };
                start += read.nets.len();
                read
            })
            .collect();
        let place = |term: &Entering| {
            let (part, net) = (netlist.part_id(&term.part)?, net_id(netlist, &term.net)?);
            let read = reads.iter().find(|read| read.part == part)?;
            let k = read.nets.iter().position(|&id| id == net)?;
            Some((read.start + k, term.sign))
        };
        let sums = (sums.iter())
            .map(|sum| sum.iter().map(place).collect::<Option<Vec<_>>>())
            .collect::<Option<Vec<_>>>()?;
        Some(Flow {
            out: vec![Followed::default(); sums.len()],
            left: vec![0.0; sums.len()],
            left_known: false,
            averaged: Averaged::default(),
            lows: Lows::default(),
            sums,
            system: System::new(&circuit.layout),
            by_net: vec![0.0; circuit.layout.size()],
            values: vec![0.0; start],
            reads,
            lines: NetLines::new(netlist),
            takers: circuit
                .actives
                .iter()
                .flat_map(|chip| takers(netlist, chip))
                .collect(),
            from: at,
            at,
        })
    }

    /// Each sum at `iterate`, a solve of `circuit` under `conditions`. Out of line, so a session
    /// that follows nothing steps as fast as one that could not.
    #[cold]
    #[inline(never)]
    pub(crate) fn read(
        &mut self,
        circuit: &Circuit,
        conditions: &Conditions<'_>,
        iterate: &Iterate,
    ) -> Vec<f64> {
        eval(
            &self.reads,
            &self.sums,
            circuit,
            conditions,
            iterate,
            &mut self.system,
            &mut self.by_net,
            &mut self.values,
        )
    }

    /// [`Self::read`] without reusing scratch buffers, for an immutable probe between steps.
    #[cold]
    #[inline(never)]
    pub(crate) fn read_once(
        &self,
        circuit: &Circuit,
        conditions: &Conditions<'_>,
        iterate: &Iterate,
    ) -> Vec<f64> {
        let mut system = System::new(&circuit.layout);
        let mut by_net = vec![0.0; circuit.layout.size()];
        let mut values = vec![0.0; self.values.len()];
        eval(
            &self.reads,
            &self.sums,
            circuit,
            conditions,
            iterate,
            &mut system,
            &mut by_net,
            &mut values,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn eval(
    reads: &[Read],
    sums: &[Vec<(usize, f64)>],
    circuit: &Circuit,
    conditions: &Conditions<'_>,
    iterate: &Iterate,
    system: &mut System,
    by_net: &mut [f64],
    values: &mut [f64],
) -> Vec<f64> {
    let x = &iterate.solution;
    let layout = &circuit.layout;
    let mut shared = Vec::new();
    for read in reads {
        let part = circuit.netlist.part(read.part);
        element::Device::stamp(
            &part.model,
            &mut Stamp::new(system, layout, read.part, iterate, conditions),
        );
        if let Some(k) = read.active {
            active::stamp(
                &circuit.actives[k],
                &conditions.cores[k],
                circuit.gate(conditions.chips, k),
                system,
                x,
                conditions.source_scale,
                conditions.at,
            );
        }
        by_net.fill(0.0);
        system.take_terms(x, by_net);
        let nets = layout.net_rows();
        for (k, net) in read.nets.iter().enumerate() {
            values[read.start + k] = match Node::from(*net) {
                Node::Row(row) => by_net[row],
                // What enters a part from the other nets leaves it to ground.
                Node::Ground => -by_net[..nets].iter().sum::<f64>(),
            };
            for extra in (conditions.extras.iter()).filter(|extra| extra.part == Some(read.part)) {
                let (enters, leaves) = (extra.a == *net, extra.b == *net);
                let sign = f64::from(u8::from(enters)) - f64::from(u8::from(leaves));
                values[read.start + k] += sign * extra.current(x);
            }
        }
        for &(diode, share) in &read.diodes {
            let amps = share * package_diode::amps(diode.volts(x));
            for (k, net) in read.nets.iter().enumerate() {
                values[read.start + k] += amps * diode.enters(*net);
            }
        }
        if let Some(Parallel { farad, .. }) = layout.parallel(read.part) {
            // The first of the capacitors in parallel stamps them all.
            shared.push((read.part, read.start, farad));
        }
    }
    for (part, start, farad) in shared {
        share(reads, values, circuit, (part, start), farad, x);
    }
    (sums.iter())
        .map(|sum| sum.iter().map(|&(k, sign)| sign * values[k]).sum())
        .collect()
}

fn share(
    reads: &[Read],
    values: &mut [f64],
    circuit: &Circuit,
    (part, start): (PartId, usize),
    farad: f64,
    x: &Solution,
) {
    let Model::Capacitor(cap) = &circuit.netlist.part(part).model else {
        return;
    };
    let probe = Probe {
        layout: &circuit.layout,
        part,
        x,
        chips: &[],
    };
    let own = probe.branch(0) * (cap.capacitance.si.get() / farad);
    let read = (reads.iter()).find(|read| read.start == start);
    for (k, net) in read.map_or(&[][..], |read| &read.nets).iter().enumerate() {
        let enters = f64::from(u8::from(*net == cap.pins[0]));
        let leaves = f64::from(u8::from(*net == cap.pins[1]));
        values[start + k] = own * (enters - leaves);
    }
}

impl Flow {
    /// Adds the step that ends at `to` with the sums `landed`.
    pub(crate) fn step(&mut self, to: Time, landed: Vec<f64>) {
        let h = (to.as_ps() - self.at.as_ps()) as f64;
        self.averaged.add(
            &mut self.out,
            (self.at, &self.left),
            (to, &landed),
            |out, a, b, bend| {
                out.integral += h * (0.5 * (a + b) + bend);
                // The square of the line plus the parabola over it that has the same average.
                let line = (a * a + a * b + b * b) / 3.0;
                out.square += h * (line + (a + b) * bend + 1.2 * bend * bend);
            },
        );
        if self.left_known {
            self.averaged
                .passed(self.at, std::mem::take(&mut self.left));
        }
        self.left_known = true;
        self.at = to;
        self.stands(landed);
    }

    /// Each sum just after a restart moved it.
    pub(crate) fn restarted(&mut self, now: Vec<f64>) {
        self.averaged.restarted();
        self.left_known = true;
        self.stands(now);
    }

    /// Each sum just after the last step.
    pub(crate) fn stands(&mut self, now: Vec<f64>) {
        for (out, &now) in self.out.iter_mut().zip(&now) {
            out.now = now;
        }
        self.left = now;
    }

    /// What it followed so far. `passed` is each net a record names.
    pub(crate) fn following(&self, netlist: &Netlist, passed: &BTreeSet<NetId>) -> Following {
        let sent = passed.iter().filter(|&&net| !self.lines.fixed(net));
        let nets: BTreeSet<NetId> = sent
            .flat_map(|&net| {
                let line = self.lines.line(net).iter().copied();
                line.filter(move |&at| at == net || self.takers.contains(&at))
            })
            .collect();
        Following {
            from: self.from,
            at: self.at,
            sums: self.out.clone(),
            passed: (nets.into_iter())
                .map(|net| netlist.net_name(net).clone())
                .collect(),
        }
    }
}
