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
use crate::active::{Chip, Core, held_low, lows_draw};
use crate::mcu::i2c_records::armed_lines;
use crate::mna::{Solution, Solver};
use crate::netlist::NetId;
use crate::newton::{self, Circuit, Conditions, Extra, History, Integration, Iterate};
use crate::session::STEP_BUDGET;

/// The active slot that holds `SCL` low, the one that holds `SDA`, and one that holds `SDA` with
/// it.
type Holders = [Option<usize>; 3];

/// Picoseconds, a step so long that every capacitor and inductor is at rest at its end.
const REST_PS: u64 = 1_000_000_000_000_000_000;

/// A bus as its records tell it.
struct Bus {
    lines: [NetId; 2],
    master: usize,
    /// The target the last address byte named.
    target: Option<usize>,
    /// What came before is counted.
    at: Time,
    low: [bool; 2],
    /// When `SCL` last fell, and the picoseconds it was low for a bit inside a byte.
    fell: Time,
    clock_low: u64,
    /// `SCL`'s falls since the START, 9 for each byte, and the bits read at its rises.
    clocks: u32,
    bits: u8,
    read: bool,
}

impl Bus {
    /// Who held the lines since the last edge, up to `edge`, and for how many picoseconds each.
    fn held(&self, edge: &I2cEdge) -> [(Holders, u64); 2] {
        let span = edge.at.as_ps().saturating_sub(self.at.as_ps());
        // Each byte's ninth clock is the other side's, and so is each byte of a read after its
        // address.
        let answers = self.clocks > 0 && self.clocks.is_multiple_of(9);
        let reads = self.read && self.clocks > 9;
        let target = self.target.unwrap_or(self.master);
        let sda = if answers != reads {
            target
        } else {
            self.master
        };
        let by = |sda: usize, with: Option<usize>| {
            let [scl, low] = self.low;
            [
                scl.then_some(self.master),
                low.then_some(sda),
                with.filter(|_| low),
            ]
        };
        // A master that acknowledged a byte of a read holds SDA until it goes on to the next. A
        // target that sends a 1 there let go at once. One that sends a 0 holds SDA with it, and
        // alone for the clock itself.
        if reads && self.clocks > 18 && self.clocks % 9 == 1 {
            if !edge.scl {
                return [(by(self.master, None), span), (by(sda, None), 0)];
            }
            let waits = span.saturating_sub(self.clock_low);
            return [
                (by(self.master, Some(target)), waits),
                (by(sda, None), span - waits),
            ];
        }
        [(by(sda, None), span), (by(sda, None), 0)]
    }

    fn take(&mut self, edge: &I2cEdge, circuit: &Circuit, x: &Solution) {
        self.low[usize::from(!edge.scl)] = !edge.high;
        match (edge.scl, edge.high) {
            (true, false) => (self.clocks, self.fell) = (self.clocks + 1, edge.at),
            (true, true) => {
                if self.clocks % 9 != 1 {
                    self.clock_low = edge.at.as_ps().saturating_sub(self.fell.as_ps());
                }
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
    /// Picoseconds each way of holding a master's lines lasted, not yet counted, and whether the
    /// run drew them already.
    lasted: BTreeMap<(usize, [NetId; 2], Holders, bool), u64>,
    /// When the run began to draw a master's lows, or stopped, as [`lows_draw`] says.
    drew: Vec<(Time, bool)>,
    /// Its own, so the run's solves stay the same.
    solver: Option<Solver>,
}

impl Lows {
    /// Notes whether the run draws the lows from `at` on, with the circuit at `x`.
    pub(super) fn note(&mut self, circuit: &Circuit, cores: &[Core], x: &Solution, at: Time) {
        let mut supplies = circuit
            .actives
            .iter()
            .filter_map(|chip| chip.supply.as_ref());
        // Any other master's are always drawn, or never.
        if let Some(supply) = supplies.find(|supply| supply.push.is_some()) {
            let draws = lows_draw(circuit, cores, supply, x);
            if self.drew.last().is_none_or(|&(_, last)| last != draws) {
                self.drew.push((at, draws));
            }
        }
    }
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
                fell: self.from,
                clock_low: 0,
                clocks: 0,
                bits: 0,
                read: false,
            });
        }
        let bus = &mut lows.buses[k];
        for edge in edges {
            let before = lows.drew.iter().rev().find(|&&(from, _)| from <= bus.at);
            let drew = before.is_none_or(|&(_, drew)| drew);
            for (held, span) in bus.held(edge) {
                if held != [None; 3] && span > 0 {
                    *(lows.lasted.entry((bus.master, lines, held, drew))).or_default() += span;
                }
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
        let rest = Conditions {
            history: History::Step(Integration {
                h_ps: REST_PS,
                coefficients: [1.0, -1.0, 0.0],
                previous: &iterate.solution,
                before: None,
            }),
            ..*conditions
        };
        let mut solver = (self.lows.solver.take()).unwrap_or_else(|| Solver::new(&circuit.layout));
        for ((master, lines, held, drew), ps) in std::mem::take(&mut self.lows.lasted) {
            // Solved until it settles, since a low may turn a part such as a resting regulator on.
            let mut sums = |extras: Vec<Extra>| {
                let extras = &extras[..];
                let conditions = Conditions { extras, ..rest };
                let start = iterate.clone();
                let settled = newton::newton(circuit, &mut solver, &conditions, start, STEP_BUDGET);
                Some(self.read(circuit, &conditions, &settled.ok()?.iterate))
            };
            let drawn = sums(match drew {
                true => drawn(circuit, &rest, master, held),
                false => Vec::new(),
            });
            let low = sums(pulled(circuit, &rest, lines, held));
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
    for (line, k) in [lines[0], lines[1], lines[1]].into_iter().zip(held) {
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
