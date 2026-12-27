//! What the lows of an I2C bus that runs as records take.
//!
//! No line of such a bus moves, so the solved circuit has none of what its pull-ups pass while a
//! line is low. Each record says when a line would have been low, and the bits say who held it. So
//! for each way the lines were held, the circuit is solved again with those pins pulling low, and
//! what that adds to each followed sum counts for as long as it lasted. Every store is at rest in
//! that solve, since what a pulse moves through a circuit in all is what it would pass at rest for
//! as long as the pulse.
//!
//! A record comes when its byte ends, so what a byte takes counts from there.

use std::collections::BTreeMap;

use orbe_mcu::I2cEdge;
use orbe_model::{Drive, Time};

use super::Flow;
use crate::active::{Chip, held_low};
use crate::mcu::i2c_records::armed_lines;
use crate::mna::{Solution, Solver};
use crate::netlist::{NetId, PartId};
use crate::newton::{self, Circuit, Conditions, History, Integration, Iterate};

/// The active slot that holds `SCL` low, and the one that holds `SDA`.
type Holders = [Option<usize>; 2];

/// Picoseconds, a step so long that every capacitor and inductor is at rest at its end.
const REST_PS: u64 = 1_000_000_000_000_000_000;

/// A conductance the circuit has none of, from `a` to `b` through a chip.
pub(super) struct Extra {
    pub(super) part: Option<PartId>,
    pub(super) a: NetId,
    pub(super) b: NetId,
    siemens: f64,
    /// Ampere it passes from `a` to `b` at 0 V.
    amps: f64,
}

impl Extra {
    pub(super) fn current(&self, x: &Solution) -> f64 {
        self.siemens * (x.voltage(self.a) - x.voltage(self.b)) + self.amps
    }
}

/// A bus as its records tell it.
struct Bus {
    lines: [NetId; 2],
    master: usize,
    /// The target the last address byte named.
    target: Option<usize>,
    /// What came before is counted.
    at: Time,
    low: [bool; 2],
    /// `SCL`'s falls since the START, 9 for each byte, and the bits read at its rises.
    clocks: u32,
    bits: u8,
    read: bool,
}

impl Bus {
    fn held(&self) -> Holders {
        // Each byte's ninth clock is the other side's, and so is each byte of a read after its
        // address.
        let answers = self.clocks > 0 && self.clocks.is_multiple_of(9);
        let reads = self.read && self.clocks > 9;
        let sda = match answers != reads {
            true => self.target.unwrap_or(self.master),
            false => self.master,
        };
        [
            self.low[0].then_some(self.master),
            self.low[1].then_some(sda),
        ]
    }

    fn take(&mut self, edge: &I2cEdge, circuit: &Circuit, x: &Solution) {
        self.low[usize::from(!edge.scl)] = !edge.high;
        match (edge.scl, edge.high) {
            (true, false) => self.clocks += 1,
            (true, true) => {
                self.bits = self.bits << 1 | u8::from(!self.low[1]);
                if self.clocks == 8 {
                    self.read = self.bits & 1 == 1;
                    self.target = target(circuit, self.lines, self.bits >> 1, x);
                }
                // The master's NACK ends a read, and the STOP after it is the master's.
                self.read &= !self.clocks.is_multiple_of(9) || self.low[1];
            }
            // SDA moves while SCL is high only at a START or a STOP.
            (false, _) if !self.low[0] => (self.clocks, self.read) = (0, false),
            (false, _) => {}
        }
    }
}

/// The active slot of the target on `lines` that answers `address`.
fn target(circuit: &Circuit, lines: [NetId; 2], address: u8, x: &Solution) -> Option<usize> {
    circuit.actives.iter().position(|chip| {
        let on = (chip.takes.i2c).is_some_and(|take| [take.scl, take.sda] == lines);
        let own = chip.core.i2c_bus().filter(|_| on).map(|bus| {
            let up = |watch: usize| chip.watches[watch].rise.at(x) > 0.0;
            bus.address + u8::from(bus.address_high.is_some_and(up))
        });
        own == Some(address)
    })
}

#[derive(Default)]
pub(super) struct Lows {
    buses: Vec<Bus>,
    /// Picoseconds each way of holding a master's lines lasted, not yet counted.
    lasted: BTreeMap<(usize, [NetId; 2], Holders), u64>,
    /// Its own, so the run's solves stay the same.
    solver: Option<Solver>,
}

impl Flow {
    /// Hears `edges`, what a record says `lines` would have done since the record before, with
    /// the circuit at `x`.
    #[cold]
    pub(crate) fn hear(
        &mut self,
        circuit: &Circuit,
        lines: [NetId; 2],
        edges: &[I2cEdge],
        x: &Solution,
    ) {
        let lows = &mut self.lows;
        let known = lows.buses.iter().position(|bus| bus.lines == lines);
        let k = known.unwrap_or(lows.buses.len());
        if known.is_none() {
            let sends = |chip: &Chip| armed_lines(chip).contains(&lines);
            let Some(master) = circuit.actives.iter().position(sends) else {
                return;
            };
            lows.buses.push(Bus {
                lines,
                master,
                target: None,
                at: self.from,
                low: [false; 2],
                clocks: 0,
                bits: 0,
                read: false,
            });
        }
        let bus = &mut lows.buses[k];
        for edge in edges {
            let span = edge.at.as_ps().saturating_sub(bus.at.as_ps());
            let held = bus.held();
            if held != [None; 2] && span > 0 {
                *lows.lasted.entry((bus.master, lines, held)).or_default() += span;
            }
            bus.at = bus.at.max(edge.at);
            bus.take(edge, circuit, x);
        }
    }

    /// Adds what the lows heard since the last call took, with the circuit at `iterate`.
    #[cold]
    pub(crate) fn count_lows(
        &mut self,
        circuit: &Circuit,
        conditions: &Conditions<'_>,
        iterate: &Iterate,
    ) {
        if self.lows.lasted.is_empty() {
            return;
        }
        let conditions = Conditions {
            history: History::Step(Integration {
                h_ps: REST_PS,
                coefficients: [1.0, -1.0, 0.0],
                previous: &iterate.solution,
                before: None,
            }),
            ..*conditions
        };
        let mut solver = (self.lows.solver.take()).unwrap_or_else(|| Solver::new(&circuit.layout));
        for ((master, lines, held), ps) in std::mem::take(&mut self.lows.lasted) {
            let mut sums = |extras: Vec<Extra>| {
                let system = solver.reset(&circuit.layout, conditions.gmin);
                newton::stamp(circuit, system, &conditions, iterate);
                for extra in &extras {
                    system.conductance(extra.a, extra.b, extra.siemens);
                    system.current(extra.a, extra.b, extra.amps);
                }
                let x = solver.solve(false).ok()?;
                Some(self.read_at(circuit, &conditions, iterate, &x, &extras))
            };
            let drawn = sums(drawn(circuit, &conditions, master, held));
            let low = sums(pulled(circuit, &conditions, lines, held));
            let span = ps as f64;
            for (k, out) in self.out.iter_mut().enumerate() {
                // A circuit with no such solution has no number from here on.
                let more = match (&low, &drawn) {
                    (Some(low), Some(drawn)) => low[k] - drawn[k],
                    _ => f64::NAN,
                };
                out.integral += span * more;
                out.square += span * more * (2.0 * out.now + more);
            }
        }
        self.lows.solver = Some(solver);
    }
}

/// Each holder's pin pulling its line low, in place of the pull-up it has there.
fn pulled(
    circuit: &Circuit,
    conditions: &Conditions<'_>,
    lines: [NetId; 2],
    held: Holders,
) -> Vec<Extra> {
    let mut extras = Vec::new();
    for (line, k) in lines.into_iter().zip(held) {
        let Some(k) = k else { continue };
        let (chip, core) = (&circuit.actives[k], &conditions.cores[k]);
        let pins = chip.outputs.iter().enumerate();
        for (n, output) in pins.filter(|(_, output)| output.pin == line) {
            let siemens = 1.0 / core.weakened(n, output.low.resistance);
            let mut add = |b: NetId, siemens: f64, amps: f64| {
                extras.push(Extra {
                    part: chip.part,
                    a: line,
                    b,
                    siemens,
                    amps,
                });
            };
            add(output.gnd, siemens, -output.low.drop * siemens);
            let ohm = match core.pulls_up_strong(n) {
                true => output.strong_pull_up,
                false => output.pull_up,
            };
            if let (Drive::PullUp, Some(ohm)) = (core.drive()[n], ohm) {
                add(output.vcc, -1.0 / ohm, 0.0);
            }
        }
    }
    extras
}

/// What the run draws already for the same lows, all through the master, as [`held_low`] says.
fn drawn(
    circuit: &Circuit,
    conditions: &Conditions<'_>,
    master: usize,
    held: Holders,
) -> Vec<Extra> {
    let (chip, core) = (&circuit.actives[master], &conditions.cores[master]);
    let lanes = (0..2).filter(|&lane| held[lane].is_some());
    lanes
        .flat_map(|lane| held_low(chip, core, lane))
        .map(|(a, b, siemens)| Extra {
            part: chip.part,
            a,
            b,
            siemens,
            amps: 0.0,
        })
        .collect()
}
