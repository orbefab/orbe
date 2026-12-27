//! The current at a part's pins, read from the solved circuit.
//!
//! A solve balances the currents that every part's stamp takes from each net. So one part's own
//! stamp, evaluated at the solution, is the current that enters it from each net. That holds for
//! every kind, a chip's outputs included, and needs nothing from the kind. A reader names sums of
//! those currents, and each accepted step adds to their integrals. It only reads what the run
//! solved, and a session that follows nothing does none of it.

use std::collections::BTreeSet;

use orbe_model::Time;

use crate::active::route::NetLines;
use crate::active::{self, Chip};
use crate::element;
use crate::mna::{Node, Parallel, Probe, Solution, Stamp, System};
use crate::name::Name;
use crate::netlist::{NetId, Netlist, PartId};
use crate::newton::{Circuit, Conditions, Iterate};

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
    /// would take.
    pub passed: Vec<Name>,
}

/// A part whose stamp the followed sums read, with the row its nets' currents start at.
struct Read {
    part: PartId,
    /// The active chip the part is, by slot.
    active: Option<usize>,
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
    out: Vec<Followed>,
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
        let layout = &circuit.layout;
        let mut shared = Vec::new();
        for read in &self.reads {
            let part = circuit.netlist.part(read.part);
            element::Device::stamp(
                &part.model,
                &mut Stamp::new(&mut self.system, layout, read.part, iterate, conditions),
            );
            if let Some(k) = read.active {
                active::stamp(
                    &circuit.actives[k],
                    &conditions.cores[k],
                    circuit.gate(conditions.chips, k),
                    &mut self.system,
                    &iterate.solution,
                    conditions.source_scale,
                    conditions.at,
                );
            }
            self.by_net.fill(0.0);
            self.system.take_terms(&iterate.solution, &mut self.by_net);
            let nets = layout.net_rows();
            for (k, net) in read.nets.iter().enumerate() {
                self.values[read.start + k] = match Node::from(*net) {
                    Node::Row(row) => self.by_net[row],
                    // What enters a part from the other nets leaves it to ground.
                    Node::Ground => -self.by_net[..nets].iter().sum::<f64>(),
                };
            }
            if let Some(Parallel { farad, .. }) = layout.parallel(read.part) {
                // The first of the capacitors in parallel stamps them all.
                shared.push((read.part, read.start, farad));
            }
        }
        for (part, start, farad) in shared {
            self.share(circuit, (part, start), farad, &iterate.solution);
        }
        (self.sums.iter())
            .map(|sum| sum.iter().map(|&(k, sign)| sign * self.values[k]).sum())
            .collect()
    }

    fn share(
        &mut self,
        circuit: &Circuit,
        (part, start): (PartId, usize),
        farad: f64,
        x: &Solution,
    ) {
        let crate::netlist::Model::Capacitor(cap) = &circuit.netlist.part(part).model else {
            return;
        };
        let probe = Probe {
            layout: &circuit.layout,
            part,
            x,
        };
        let own = probe.branch(0) * (cap.capacitance.si.get() / farad);
        let read = (self.reads.iter()).find(|read| read.start == start);
        for (k, net) in read.map_or(&[][..], |read| &read.nets).iter().enumerate() {
            let enters = f64::from(u8::from(*net == cap.pins[0]));
            let leaves = f64::from(u8::from(*net == cap.pins[1]));
            self.values[start + k] = own * (enters - leaves);
        }
    }

    /// Adds the step that ends at `to` with the sums `landed`.
    pub(crate) fn step(&mut self, to: Time, landed: Vec<f64>) {
        let h = (to.as_ps() - self.at.as_ps()) as f64;
        for ((out, &a), &b) in self.out.iter_mut().zip(&self.left).zip(&landed) {
            out.integral += h * 0.5 * (a + b);
            out.square += h * (a * a + a * b + b * b) / 3.0;
        }
        self.at = to;
        self.stands(landed);
    }

    /// Each sum just after the last step, where following began or a restart moved it.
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
