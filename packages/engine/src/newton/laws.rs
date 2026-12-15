//! Whether a solution the rail island read from its step's closed form, not solved by Newton's
//! method, meets every nonlinear law of the circuit within Newton's tolerance.
//!
//! Such a solution, a row inside the step at share `s` of it, is the line between the step's
//! ends moved along the landing's responses, [`crate::rail::Rail::linear_row`]. Each end met
//! its own linearization of every nonlinear part, and the responses carry the landing's. So on
//! each row of the system a part adds to, the row's part's terms are `s` of the landing's
//! linearization at the landing, `1 - s` of the start's own at the start, and the landing's
//! slope along the move off the line. With `c(x; a)` what the part adds to its rows at `x`
//! linearized at `a`, and `d(x) = c(x; landing) - c(x; x)` how far the landing's
//! linearization stands from the part's law at `x`, the row's residual on those rows is
//! `d(row) - (1 - s) d(start)`.
//!
//! A part that keeps its regime across the step curves alike at both, and the two terms cancel
//! to its curvature over the row's distance from the ends. A part that changes regime, a diode
//! on at the start and off at the landing, leaves the start's term whole, however well the
//! landing's linearization holds at the row. A solution moved along the responses from the
//! landing alone, as the integrals' correction reads, has `s = 1`.
//!
//! Each part's terms are read by stamping it alone, so the residual takes every current and law
//! it adds: a junction's current, a regulator's ground current as well as its output law, an
//! op-amp's supply split. An active chip's draw is the one other term linearized at the
//! iterate, and is read from [`orbe_model::Draw::at`]. A row passes when every residual is
//! within Newton's tolerance: on a pin's net, `RELTOL` of the current the part carries at that
//! pin, and `ABSTOL`; on a node of its own, which the current through the part flows through,
//! `RELTOL` of the largest current it carries at any pin, and `ABSTOL`; on a branch's law,
//! `RELTOL` of the largest voltage at its pins, and `VNTOL`. Each pin takes its own scale
//! because one pin may carry a thousand times another's current: an op-amp sourcing 33 mA at
//! its output scaled every pin's tolerance to 33 nA, over the whole 15 nA its inputs draw, and
//! their bias current turned off inside a step unseen. A part whose junction Newton would
//! limit from the landing's fails, as it fails Newton's own check.

use crate::element::Device;
use crate::mna::{Node, Probe, Solution, Stamp, System};
use crate::netlist::{NetId, PartId};

use super::{ABSTOL, Circuit, Conditions, Iterate, RELTOL, VNTOL};

/// The nonlinear laws of a step's circuit, linearized at its landing, and how far that
/// linearization stood from them at the step's start.
pub(crate) struct Laws<'a> {
    circuit: &'a Circuit,
    conditions: &'a Conditions<'a>,
    landing: &'a Iterate,
    parts: Vec<Part>,
    draws: Vec<Drawn>,
    /// Stamps one part at a time. Its pattern is empty, so every entry is kept aside.
    scratch: System,
    entries: Vec<(usize, usize, f64)>,
    rhs: Vec<f64>,
    /// The solution checked, with its junctions as Newton would limit them from the landing's.
    at: Iterate,
    /// Whether the step's start meets the landing's linearization, [`Laws::at_start`].
    at_start: bool,
}

/// One nonlinear part.
struct Part {
    id: PartId,
    /// The rows it adds to: its pins' nets, then its own nodes and branches.
    rows: Vec<usize>,
    /// How many of `rows` are its pins'.
    pins: usize,
    /// Whether each of `rows` is a node's current law.
    nodes: Vec<bool>,
    /// Its stamp linearized at the landing, as `System::drain` gives it.
    entries: Vec<(usize, usize, f64)>,
    rhs: Vec<f64>,
    /// `d` at the step's start, on each of `rows`.
    start: Vec<f64>,
}

/// One active chip's draw.
struct Drawn {
    vcc: NetId,
    gnd: NetId,
    draw: orbe_model::Draw,
    /// The landing's supply voltage, and the draw's current and slope there.
    landing: (f64, f64, f64),
    /// `d` at the step's start, on `vcc`.
    start: f64,
}

/// Each of `rows`, `sum(value * x[col]) - rhs` over `entries`, into `out`.
fn terms(entries: &[(usize, usize, f64)], rhs: &[f64], x: &[f64], out: &mut Vec<f64>) {
    out.clear();
    out.extend(rhs.iter().map(|b| -b));
    for &(at, col, value) in entries {
        out[at] += value * x[col];
    }
}

impl<'a> Laws<'a> {
    /// The laws of `circuit` in `conditions`, the landing's, linearized at `landing`, and how
    /// far that stood from each at `start`, the step's start, whose own linearization it met.
    pub(crate) fn new(
        circuit: &'a Circuit,
        conditions: &'a Conditions<'a>,
        landing: &'a Iterate,
        start: &Iterate,
    ) -> Laws<'a> {
        let layout = &circuit.layout;
        let mut scratch = System::new(layout);
        let (mut entries, mut rhs) = (Vec::new(), Vec::new());
        let (mut at_start, mut own) = (Vec::new(), Vec::new());
        let mut at_start_held = true;
        let parts: Vec<Part> = (circuit.nonlinear_parts.iter())
            .map(|&id| {
                let model = &circuit.netlist.part(id).model;
                let mut rows: Vec<usize> = Vec::new();
                for &net in model.pins() {
                    if let Node::Row(row) = Node::from(net)
                        && !rows.contains(&row)
                    {
                        rows.push(row);
                    }
                }
                let pins = rows.len();
                rows.extend(layout.own_rows(id));
                let nodes = rows.iter().map(|&row| layout.is_node_row(row)).collect();
                let mut stamp = |iterate: &Iterate, entries: &mut _, rhs: &mut _| {
                    let mut stamp = Stamp::new(&mut scratch, layout, id, iterate, conditions);
                    model.stamp(&mut stamp);
                    scratch.drain(&rows, entries, rhs);
                };
                let (mut lin_entries, mut lin_rhs) = (Vec::new(), Vec::new());
                stamp(landing, &mut lin_entries, &mut lin_rhs);
                stamp(start, &mut entries, &mut rhs);
                let x0 = start.solution.components();
                terms(&lin_entries, &lin_rhs, x0, &mut at_start);
                terms(&entries, &rhs, x0, &mut own);
                let start = at_start.iter().zip(&own).map(|(a, b)| a - b).collect();
                let part = Part {
                    id,
                    rows,
                    pins,
                    nodes,
                    entries: lin_entries,
                    rhs: lin_rhs,
                    start,
                };
                at_start_held &= meets(&part, (&at_start, &own), x0, |k| part.start[k]);
                part
            })
            .collect();
        let draws: Vec<Drawn> = (circuit.draw_actives.iter())
            .filter_map(|&k| {
                let chip = &circuit.actives[k];
                let (vcc, gnd) = chip.draw?;
                let core = &conditions.cores[k];
                let draw = match circuit.released(conditions.chips, k) {
                    true => core.released_draw(),
                    false => core.draw(),
                };
                let supply = |x: &Solution| x.voltage(vcc) - x.voltage(gnd);
                let v1 = supply(&landing.solution);
                let (i1, g1) = draw.at(v1);
                let v0 = supply(&start.solution);
                let (linear, own) = (i1 + g1 * (v0 - v1), draw.at(v0).0);
                let start = linear - own;
                at_start_held &= drawn_within(start, linear, own);
                Some(Drawn {
                    vcc,
                    gnd,
                    draw,
                    landing: (v1, i1, g1),
                    start,
                })
            })
            .collect();
        Laws {
            circuit,
            conditions,
            landing,
            parts,
            draws,
            scratch,
            entries,
            rhs,
            at: landing.clone(),
            at_start: at_start_held,
        }
    }

    /// Whether the step's start meets every law as the landing's linearization of it, within
    /// Newton's tolerance as the module says. Where it does, every part keeps the landing's
    /// slope across the step, up to its curvature over a move Newton cannot tell from none.
    pub(crate) fn at_start(&self) -> bool {
        self.at_start
    }

    /// Whether `x`, standing `behind` of the step back from its landing toward its start, `1 - s`
    /// for a row at share `s`, meets every law as the module says. Gives `x` back.
    pub(crate) fn hold(&mut self, x: Solution, behind: f64) -> (bool, Solution) {
        self.at.solution = x;
        let held = self.within(behind);
        let x = std::mem::replace(&mut self.at.solution, Solution::zeros(0));
        (held, x)
    }

    fn within(&mut self, behind: f64) -> bool {
        let Laws {
            circuit,
            conditions,
            landing,
            parts,
            draws,
            scratch,
            entries,
            rhs,
            at,
            at_start: _,
        } = self;
        let layout = &circuit.layout;
        let (at_time, side) = (conditions.at, conditions.side());
        for part in parts.iter() {
            let slots = layout.junction_slots(part.id);
            let probe = Probe {
                layout,
                part: part.id,
                x: &at.solution,
            };
            let model = &circuit.netlist.part(part.id).model;
            let update = model.update(
                &probe,
                at_time,
                side,
                &landing.junctions[slots.clone()],
                &mut at.junctions[slots],
            );
            if update.limited {
                return false;
            }
        }
        let x = at.solution.components();
        let (mut linear, mut own) = (Vec::new(), Vec::new());
        for part in parts.iter() {
            let model = &circuit.netlist.part(part.id).model;
            let mut stamp = Stamp::new(scratch, layout, part.id, at, conditions);
            model.stamp(&mut stamp);
            scratch.drain(&part.rows, entries, rhs);
            terms(&part.entries, &part.rhs, x, &mut linear);
            terms(entries, rhs, x, &mut own);
            let residual = |k: usize| linear[k] - own[k] - behind * part.start[k];
            if !meets(part, (&linear, &own), x, residual) {
                return false;
            }
        }
        draws.iter().all(|drawn| {
            let v = at.solution.voltage(drawn.vcc) - at.solution.voltage(drawn.gnd);
            let (v1, i1, g1) = drawn.landing;
            let linear = i1 + g1 * (v - v1);
            let (own, _) = drawn.draw.at(v);
            drawn_within(linear - own - behind * drawn.start, linear, own)
        })
    }
}

/// Whether `residual(k)` on each of `part`'s rows is within Newton's tolerance there, as the
/// module says, where its terms read `linear` as the landing linearizes them and `own` as `x`
/// does, at `x`.
fn meets(
    part: &Part,
    (linear, own): (&[f64], &[f64]),
    x: &[f64],
    residual: impl Fn(usize) -> f64,
) -> bool {
    let pins = 0..part.pins;
    let carries = |k: usize| linear[k].abs().max(own[k].abs());
    let current = pins.clone().fold(0.0f64, |most, k| most.max(carries(k)));
    let voltage = (part.rows[pins].iter()).fold(0.0f64, |most, &row| most.max(x[row].abs()));
    (0..part.rows.len()).all(|k| {
        let tolerance = match (part.nodes[k], k < part.pins) {
            (true, true) => RELTOL * carries(k) + ABSTOL,
            (true, false) => RELTOL * current + ABSTOL,
            (false, _) => RELTOL * voltage + VNTOL,
        };
        let residual = residual(k);
        !residual.is_nan() && residual.abs() <= tolerance
    })
}

/// Whether a draw's `residual` is within Newton's tolerance of the larger of its `linear` and
/// `own` currents.
fn drawn_within(residual: f64, linear: f64, own: f64) -> bool {
    residual.abs() <= RELTOL * linear.abs().max(own.abs()) + ABSTOL
}
