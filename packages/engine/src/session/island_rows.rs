//! The rows inside a rail island's step that its readers take, and the correction its integrals
//! take, [`crate::rail::Rail::inside`].
//!
//! A row inside the step is read from the step's closed form, not solved. The landing's own
//! factorization gives the whole solution's response to each member's companion source, `k`
//! substitutions, the same the refit takes. The row is the straight line between the step's
//! ends moved along those responses until each member stands on its closed form. Every other
//! unknown then answers the members' departure from their line as the landing's linearized
//! circuit does, while the drive of the rest of the circuit moves on its line, as the island's
//! step takes it to. A part that moves far between the row and the landing is off by the
//! second order of that move, so each nonlinear part checks its law at the row, linearized at
//! the landing, as Newton's own iterations do. A row a part does not pass, or whose watches read
//! other levels than the step's start, is solved by Newton's method instead, so a flip inside
//! the step cuts it as before.
//!
//! The readers integrate each column on the trapezoid through the rows, where the members move
//! on their closed form between them. The difference on each member has a closed form too,
//! [`crate::rail::Departures`]. Each column answers it through the same responses, so where a
//! member's is over its tolerance times the step, each column's integral takes the column's
//! change along the responses that move the members by it, read by a central difference at the
//! landing as wide as the members stray. That change is the landing's, and the members depart
//! all along the step, so it holds only where the landing's linearization holds across the
//! step: at its start, at every row inside it, and at each end of the difference. A diode that
//! conducts at the start and is off at the landing answers a departure early in the step far
//! more than its landing's slope says, and a correction read at that landing missed its current's
//! integral by four times its bound. Where the linearization does not hold, the readers take
//! rows halfway between the rows, until the trapezoid through them is within tolerance. Where
//! no more rows can be taken, as at [`crate::rail::Rail::finer`]'s limits or past a row that
//! could not be read, the step is refused and taken again in half. A refused step of 1 ps is
//! taken with its stores on the formula.

use orbe_model::Time;

use super::{Accepted, Formula, attempt, solve_inside};
use crate::RunStats;
use crate::active;
use crate::finite::Finite;
use crate::lte::{self, Past, Stores};
use crate::mna::{Solution, Solver};
use crate::newton::{Circuit, Conditions, Converged, History, Laws, Side};
use crate::observe::{self, Columns};
use crate::rail::{Departures, Responses};
use crate::step::Plan;

/// The most the central difference moves the member that departs most, in volts: far under any
/// part's own curvature.
const NUDGE: f64 = 1e-4;

/// The least the central difference moves it, in volts, where the difference of a column's
/// reads still stands far above their rounding.
const FINEST: f64 = 1e-9;

/// The rows inside a rail island's step its readers take, each at its time, whether the step
/// bent, and what each column's integral over the step takes besides their trapezoid, in its
/// unit times seconds.
#[derive(Debug, Default)]
pub(crate) struct RowsInside {
    pub(crate) rows: Vec<(Time, Vec<Finite>)>,
    pub(crate) bent: bool,
    pub(crate) correction: Option<Vec<f64>>,
}

impl RowsInside {
    /// The correction in the integrals' unit, the column's unit times picoseconds.
    pub(crate) fn add_to(&self, integrals: &mut [f64]) {
        if let Some(correction) = &self.correction {
            for (sum, by) in integrals.iter_mut().zip(correction) {
                *sum += by * 1e12;
            }
        }
    }
}

/// What a step's rows found: the rows, a watch that flipped at a row, with that row's solve, or
/// that no rows the step can take bring its trapezoid to the members' closed form, so its
/// readers cannot take the step.
pub(crate) enum Found {
    Rows(RowsInside),
    Flipped(Time, Converged),
    Refused,
}

/// What the rows of one step read.
pub(crate) struct Step<'a> {
    pub(crate) circuit: &'a Circuit,
    pub(crate) columns: &'a Columns,
    pub(crate) stores: &'a Stores,
    pub(crate) from: &'a Accepted,
    pub(crate) cores: &'a [active::Core],
    /// The landing and its step in ps.
    pub(crate) to: (Time, &'a Converged),
    pub(crate) budget: u32,
}

/// The rows inside the island's step `step`, as the module says, and the responses they read,
/// when they needed them. The responses are taken on `solver` when `fresh`, where the last
/// system it solved is the landing's, and otherwise on the step solved again. With `watch`, a
/// row whose watch flips ends the search.
pub(crate) fn rows(
    step: Step<'_>,
    solver: &mut Solver,
    fresh: bool,
    watch: bool,
    stats: &mut RunStats,
) -> (Found, Option<Responses>) {
    let Step {
        circuit,
        columns,
        stores,
        from,
        cores,
        to: (at, converged),
        budget,
    } = step;
    let rail = &circuit.rail;
    let h = at.as_ps() - from.at.as_ps();
    let next = (&converged.iterate.solution, &converged.moved[..]);
    let start = (from.at, &from.iterate.solution);
    let mut found = rail.inside(&from.island, start, h, next, (stores, &from.ranges));
    let bent = found.bent;
    let needed = !found.at.is_empty() || found.departures.is_some_and(|d| d.over);
    let responses = match (needed, fresh) {
        (false, _) => None,
        (true, true) => rail.responses(solver, circuit.layout.size()),
        (true, false) => responses_again(circuit, solver, from, cores, (at, converged), budget),
    };
    // The landing's own conditions, which every part's laws are read in.
    let integration = from.past.integration(from.at, &from.iterate.solution, h);
    let conditions = Conditions {
        at,
        history: History::Step(integration),
        chips: &from.chips,
        cores,
        dropped: &from.switches().dropped,
        ..Conditions::NOMINAL
    };
    let mut laws = (responses.is_some() && !circuit.linear)
        .then(|| Laws::new(circuit, &conditions, &converged.iterate, &from.iterate));
    // The landing's linearization holds across the step only where its start meets it too,
    // and every row inside held it.
    let mut across = laws.as_ref().is_none_or(Laws::at_start);
    let mut hold = |x: Solution, behind: f64| match laws.as_mut() {
        Some(laws) => laws.hold(x, behind),
        None => (true, x),
    };
    let ends = (&from.iterate.solution, &converged.iterate.solution);
    let mut rows: Vec<(Time, Vec<Finite>)> = Vec::with_capacity(found.at.len());
    let mut dropped = false;
    loop {
        let mut added = Vec::with_capacity(found.at.len());
        for (&inner, state) in found.at.iter().zip(&found.states) {
            let share = (inner.as_ps() - from.at.as_ps()) as f64 / h as f64;
            let linear = (responses.as_ref()).and_then(|r| rail.linear_row(r, ends, share, state));
            let flips = |x: &Solution| circuit.watches.levels(x, Some(&from.levels)) != from.levels;
            let (linear, held) = match linear {
                Some(x) => {
                    let (held, x) = hold(x, 1.0 - share);
                    (Some(x), held)
                }
                None => (None, false),
            };
            let solved = match linear {
                Some(x) if held && !(watch && flips(&x)) => {
                    stats.inside_rows += 1;
                    #[cfg(test)]
                    if tests::watching() {
                        let newton =
                            step_again(circuit, solver, from, cores, inner, converged, budget);
                        tests::against_newton(&newton, &x);
                    }
                    Some(x)
                }
                linear => {
                    across = false;
                    let (solved, solves) = solve_inside(
                        circuit,
                        solver,
                        from,
                        cores,
                        inner,
                        [&from.iterate, &converged.iterate],
                        budget,
                    );
                    stats.inside_probes += 1;
                    stats.inside_iterations += solves;
                    match solved {
                        Some(solved) if watch && flips(&solved.iterate.solution) => {
                            return (Found::Flipped(inner, solved), responses);
                        }
                        Some(solved) => Some(solved.iterate.solution),
                        // A row that cannot be solved reads the line it would have stood on.
                        None => linear,
                    }
                }
            };
            match solved.map(|x| observe::row(circuit, columns, &x, inner, Side::Before)) {
                Some(Ok(row)) => added.push((inner, row)),
                _ => dropped = true,
            }
        }
        rows.extend(added);
        rows.sort_by_key(|(at, _)| *at);
        let kept: Vec<Time> = rows.iter().map(|(at, _)| *at).collect();
        let departures = match dropped {
            false => found.departures,
            true => rail.departures(&from.island, start, h, next, (stores, &from.ranges), &kept),
        };
        let over = departures.is_none_or(|d| d.over);
        let correction = (departures.filter(|d| d.over && across))
            .zip(responses.as_ref())
            .and_then(|(d, r)| correction(circuit, columns, r, (at, converged), (d, h), &mut hold));
        // Where some member departs from the trapezoid through the rows by more than its
        // tolerance, and the landing's linearized circuit cannot carry that to each column, the
        // readers take rows halfway between, until none does.
        let finer = match (over, &correction, dropped) {
            (true, None, false) => {
                rail.finer(&from.island, start, h, next, (stores, &from.ranges), &kept)
            }
            _ => None,
        };
        match finer {
            Some(finer) => {
                stats.inside_halved += 1;
                found = finer;
            }
            // Rows that cannot be halved further, or a row that could not be read, leave the
            // trapezoid as far from the members' closed form as they stand: the step is refused.
            None if over && correction.is_none() => return (Found::Refused, responses),
            None => {
                stats.island_steps += 1;
                stats.island_bent += u64::from(bent);
                stats.inside_corrected += u64::from(correction.is_some());
                let rows = RowsInside {
                    rows,
                    bent,
                    correction,
                };
                return (Found::Rows(rows), responses);
            }
        }
    }
}

/// Each column's change along the responses `r` that move the members by `departures`, read by
/// a central difference at the landing `to` at `at`, a step of `h_ps`. The difference moves the
/// members as far as they stray from their line over the step on average, their departures over
/// its length, within [`FINEST`] and [`NUDGE`]. `None` where a row cannot be read, or where a
/// nonlinear part does not meet its law at either end of the difference, `hold` as [`Laws`]
/// reads it: there the landing's linearized circuit does not answer the members' departure.
fn correction(
    circuit: &Circuit,
    columns: &Columns,
    r: &Responses,
    (at, to): (Time, &Converged),
    (departures, h_ps): (Departures, u64),
    mut hold: impl FnMut(Solution, f64) -> (bool, Solution),
) -> Option<Vec<f64>> {
    let by = &departures.by_member;
    let largest = by.iter().fold(0.0f64, |most, e| most.max(e.abs()));
    if largest == 0.0 || !largest.is_finite() {
        return None;
    }
    let strays = largest / (h_ps as f64 / 1e12);
    let scale = strays.clamp(FINEST, NUDGE) / largest;
    let rail = &circuit.rail;
    let x = &to.iterate.solution;
    let mut read = |scale: f64| {
        let moved = rail.moved(r, x, by, scale)?;
        let (held, moved) = hold(moved, 0.0);
        if !held {
            return None;
        }
        observe::row(circuit, columns, &moved, at, Side::Before).ok()
    };
    let (up, down) = (read(scale)?, read(-scale)?);
    Some(
        (up.iter().zip(&down))
            .map(|(u, d)| (u.get() - d.get()) / (2.0 * scale))
            .collect(),
    )
}

/// Plain BDF2 for every store, the rail island's too.
pub(crate) const PLAIN: Formula = Formula {
    euler: false,
    plain: true,
};

/// The step from `from` to `to` taken in plain BDF2 steps on `solver`, each held to its
/// tolerance as every step is, as the session would have stepped it with no island: from a
/// restart's first step after an edge, and otherwise from the whole step, which its error cuts.
/// `landed` takes each landing, and ends the steps with `None`. Gives the last solution and the
/// sum of the steps' errors over their tolerances. `None` where a step of 1 ps cannot converge
/// or is over its tolerance.
pub(crate) fn plain(
    (circuit, stores): (&Circuit, &Stores),
    from: &Accepted,
    cores: &[active::Core],
    to: Time,
    solver: &mut Solver,
    (max_step, budget): (u64, u32),
    mut landed: impl FnMut(Time, &Solution) -> Option<()>,
) -> Option<(Solution, f64)> {
    let end = to.as_ps();
    let mut made = 0.0;
    let mut at = from.clone();
    let mut h = match from.restart_row {
        Some(_) => Plan::RESTART.h,
        None => end - from.at.as_ps(),
    };
    while at.at.as_ps() < end {
        let step = h.min(end - at.at.as_ps());
        let tried = attempt(
            circuit,
            solver,
            &at,
            cores,
            step,
            &at.iterate,
            PLAIN,
            budget,
        );
        let Ok(converged) = tried else {
            if step == 1 {
                return None;
            }
            h = (step / 4).max(1);
            continue;
        };
        let error = lte::error(
            stores,
            &at.past,
            at.at,
            &at.iterate.solution,
            step,
            (&converged.iterate.solution, &converged.moved),
            &at.ranges,
        );
        if error.ratio > 1.0 {
            if step == 1 {
                return None;
            }
            h = Plan::rejected(step, error.ratio, error.order).h;
            continue;
        }
        made += error.ratio;
        h = Plan::accepted(step, error.ratio, error.order, max_step).h;
        let past = std::mem::replace(&mut at.past, Past::Start);
        at.past = past.advance(
            at.at,
            at.iterate.solution.clone(),
            step.saturating_mul(2) >= h,
        );
        at.ranges = at.ranges.with(stores, &converged.iterate.solution);
        at.at = Time::from_ps(at.at.as_ps() + step);
        at.iterate = converged.iterate;
        landed(at.at, &at.iterate.solution)?;
    }
    Some((at.iterate.solution, made))
}

/// The responses on the landing `to` of a step from `from` that a watch cut short, which the
/// session's solver may not hold the factorization of: the step solved again on a scratch copy
/// from its own solution, which converges at once.
fn responses_again(
    circuit: &Circuit,
    solver: &Solver,
    from: &Accepted,
    cores: &[active::Core],
    (at, converged): (Time, &Converged),
    budget: u32,
) -> Option<Responses> {
    let mut scratch = solver.scratch();
    attempt(
        circuit,
        &mut scratch,
        from,
        cores,
        at.as_ps() - from.at.as_ps(),
        &converged.iterate,
        Formula::STEP,
        budget,
    )
    .ok()?;
    circuit.rail.responses(&mut scratch, circuit.layout.size())
}

/// Tests only: the row at `inner` solved by Newton's method.
#[cfg(test)]
fn step_again(
    circuit: &Circuit,
    solver: &Solver,
    from: &Accepted,
    cores: &[active::Core],
    inner: Time,
    converged: &Converged,
    budget: u32,
) -> Option<Solution> {
    let (solved, _) = solve_inside(
        circuit,
        solver,
        from,
        cores,
        inner,
        [&from.iterate, &converged.iterate],
        budget,
    );
    solved.map(|solved| solved.iterate.solution)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use crate::mna::Solution;
    use crate::netlist::Netlist;

    thread_local! {
        /// How far each row read from the closed form stood from its Newton solve, over the
        /// largest unknown, while a test watches.
        static APART: RefCell<Option<Vec<f64>>> = const { RefCell::new(None) };
    }

    pub(super) fn watching() -> bool {
        APART.with(|apart| apart.borrow().is_some())
    }

    pub(super) fn against_newton(newton: &Option<Solution>, linear: &Solution) {
        APART.with(|apart| {
            if let Some(apart) = apart.borrow_mut().as_mut() {
                let newton = newton.as_ref().expect("a linear circuit's row converges");
                let (a, b) = (linear.components(), newton.components());
                let largest = b.iter().fold(0.0f64, |m, v| m.max(v.abs()));
                let off = a
                    .iter()
                    .zip(b)
                    .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()));
                apart.push(off / largest);
            }
        });
    }

    /// A 5 V step behind 0.1 ohm into 10 uF, coupled through 4.7 kohm to 1 uF loaded by 1 kohm:
    /// a fast pole and a slow one, a linear circuit whose drive holds between its edges.
    fn two_poles() -> Netlist {
        let text = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": {
                "stop_ps": 20_000_000_000_u64, "max_step_ps": 5_000_000_000_u64,
                "grid_ps": 1_000_000_000_u64 } },
            "ground": "gnd",
            "nets": ["gnd", "vin", "a", "b"],
            "parts": [
                { "name": "v1", "kind": "voltage_source", "pins": { "p": "vin", "n": "gnd" },
                  "voltage": { "kind": "steps", "initial": { "value": 0.0, "unit": "V" },
                    "events": [
                      { "t_ps": 1_000_000_000_u64, "level": { "value": 5.0, "unit": "V" } },
                      { "t_ps": 9_000_000_000_u64, "level": { "value": 1.0, "unit": "V" } }
                    ] } },
                { "name": "r1", "kind": "resistor", "pins": { "a": "vin", "b": "a" },
                  "resistance": { "value": 0.1, "unit": "ohm" }, "ratings": { "power": null } },
                { "name": "c1", "kind": "capacitor", "pins": { "a": "a", "b": "gnd" },
                  "capacitance": { "value": 10e-6, "unit": "F" }, "initial": null },
                { "name": "r2", "kind": "resistor", "pins": { "a": "a", "b": "b" },
                  "resistance": { "value": 4700.0, "unit": "ohm" }, "ratings": { "power": null } },
                { "name": "c2", "kind": "capacitor", "pins": { "a": "b", "b": "gnd" },
                  "capacitance": { "value": 1e-6, "unit": "F" }, "initial": null },
                { "name": "r3", "kind": "resistor", "pins": { "a": "b", "b": "gnd" },
                  "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } }
            ]
        });
        crate::netlist::parse(text.to_string().as_bytes()).unwrap()
    }

    /// On a linear circuit a row read from the closed form is the row Newton's method solves
    /// there: every unknown answers the members through the same linear network. They part only
    /// by the fit, which keeps 24 bits of `Y`, so the closed form the row stands on is the one
    /// Newton's companion takes to within `2^-24` of the circuit's currents.
    #[test]
    fn a_row_from_the_closed_form_is_newton_s_row_on_a_linear_circuit() {
        APART.with(|apart| *apart.borrow_mut() = Some(Vec::new()));
        let (_, stats) = crate::simulate_stats(&two_poles());
        let apart = APART.with(|apart| apart.borrow_mut().take().unwrap());
        assert!(stats.island_steps > 10, "{stats:?}");
        assert_eq!(apart.len() as u64, stats.inside_rows, "{stats:?}");
        assert!(stats.inside_rows >= 10, "the case bends: {stats:?}");
        let worst = apart.iter().fold(0.0f64, |m, v| m.max(*v));
        assert!(worst <= libm::exp2(-24.0), "{worst:e}");
    }
}
