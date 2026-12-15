//! The rows inside a rail island's step that its readers take, and what its integrals take
//! besides the trapezoid through them, [`crate::rail::Rail::inside`].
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
//! Each column is held to its own bar between the rows: [`SPAN`] of its span over the run so
//! far, with a floor in its unit, [`floor`]. The members' tolerance does not say how far a
//! column bends between two rows. A resistor's power is the square of its current, and bends
//! where the current runs straight. A capacitor's current behind 50 mohm moves 20 A per volt its
//! voltage leaves its line, so it bends by 50 pA while the voltage bends by 2.5 nV, under the
//! 1 nV floor the member is held to. So each piece between two rows, the step's ends and the
//! members' turns included, reads a row at its middle. Where no column stands further from the
//! piece's chord there than [`CHORD`] of its bar, the piece takes the parabola through its ends
//! and its middle, and its trapezoid Simpson's correction. Where one does, the middle's row is
//! kept, and the piece reads a row at each quarter. Where the parabola through its ends and its
//! middle holds both quarters as close, and no column's parabola through a half's ends and its
//! quarter turns further than that past the half's rows, which the envelope reads alone, each
//! half takes that parabola. Otherwise each half is read the same way, its quarter its middle.
//! A column that is known no better than its last bits is held to them as well: the solve's
//! rounding of its unknowns, and the closed form's of the members' states, carried along the
//! responses, as where a source's current behind 50 mohm reads 20 A per volt of a 48 V rail's
//! last place, 7 pW of its power.
//!
//! A stop inside the step, as a live session or a run's grid makes, reads its integrals from
//! the landing's own rows and parabolas up to the stop, [`RowsInside::integrals_to`], so the
//! integrals at every stop and at the landing lie on one curve, and an interval between two
//! stops reads that curve over it. Read from a step of its own to the stop, its error stood
//! apart from the landing's, and an interval of 3 us before a landing read 41 times its bar.
//!
//! Where the rows a step reads pass [`MOST_ROWS`], or its rows need more than [`MOST_SOLVED`]
//! solves by Newton's method, or a row cannot be read, the step is refused and taken again in
//! half. A refused step of 1 ps is taken with its stores on the formula.

use orbe_model::Time;

use super::{Accepted, Formula, attempt, solve_inside};
use crate::RunStats;
use crate::active;
use crate::finite::Finite;
use crate::lte::Stores;
use crate::mna::{Solution, Solver};
use crate::name::{Quantity, Ref};
use crate::newton::{ABSTOL, Circuit, Conditions, Converged, History, Laws, Side, VNTOL};
use crate::observe::{self, Columns};
use crate::rail::Responses;

/// The share of a column's span over the run so far that its bar is: the share of the span a
/// reading is held to.
pub(crate) const SPAN: f64 = 1e-3;

/// The share of its bar a column may stand from a piece's chord at the piece's middle, or from
/// its parabola at a quarter, without a row there. A column that curves as a parabola leaves its
/// chord most at the middle, and one that decays inside the piece at most twice as far, near
/// its start.
const CHORD: f64 = 0.5;

/// The most rows a step reads inside it, those it tests and drops included. A step that needs
/// more is refused.
const MOST_ROWS: usize = 256;

/// The most rows of one step solved by Newton's method, each as dear as a landing. A step whose
/// rows need more, as where a diode turns on inside it, costs less taken again in half.
const MOST_SOLVED: u32 = 8;

/// A floor on each column in its own unit: 1 nV, the voltage Newton solves a node to, 1 pA, the
/// current it solves a branch to, and 1 pW. A column that has moved less than that over the run
/// reads its solve's error.
pub(crate) fn floor(reference: &Ref) -> f64 {
    match reference {
        Ref::Quantity(
            _,
            Quantity::Ib
            | Quantity::Ic
            | Quantity::Id
            | Quantity::Iin
            | Quantity::Iout
            | Quantity::I,
        ) => ABSTOL,
        Ref::Quantity(_, Quantity::P) => 1e-12,
        _ => VNTOL,
    }
}

/// Each column's least and greatest value over the run so far, and its floor.
#[derive(Clone, Debug, Default)]
pub(crate) struct Bars {
    spans: Vec<(f64, f64)>,
    floors: Vec<f64>,
}

impl Bars {
    pub(crate) fn new(columns: &Columns, row: &[Finite]) -> Bars {
        Bars {
            spans: row.iter().map(|v| (v.get(), v.get())).collect(),
            floors: columns.refs().iter().map(floor).collect(),
        }
    }

    /// Widens each column's span to take `row`.
    pub(crate) fn widen(&mut self, row: &[Finite]) {
        for ((lo, hi), v) in self.spans.iter_mut().zip(row) {
            *lo = lo.min(v.get());
            *hi = hi.max(v.get());
        }
    }

    /// Each column's bar with `rows` taken into its span as well.
    fn with<'r>(&self, rows: impl IntoIterator<Item = &'r [Finite]> + Clone) -> Vec<f64> {
        (self.spans.iter().zip(&self.floors).enumerate())
            .map(|(c, (&(lo, hi), floor))| {
                let (lo, hi) = (rows.clone().into_iter()).fold((lo, hi), |(lo, hi), row| {
                    (lo.min(row[c].get()), hi.max(row[c].get()))
                });
                SPAN * (hi - lo) + floor
            })
            .collect()
    }
}

/// The rows inside a rail island's step its readers take, each at its time, whether the step
/// bent, what each column's integral over the step takes besides their trapezoid, in its unit
/// times seconds, and the pieces between two rows that took it.
#[derive(Debug, Default)]
pub(crate) struct RowsInside {
    pub(crate) rows: Vec<(Time, Vec<Finite>)>,
    pub(crate) bent: bool,
    pub(crate) correction: Option<Vec<f64>>,
    pieces: Vec<Piece>,
}

/// A piece between two rows whose columns take the parabola through its ends and its middle:
/// its ends, its middle's share of it, and how far each column stood from the piece's chord
/// there.
#[derive(Debug)]
struct Piece {
    from: Time,
    to: Time,
    share: f64,
    departs: Vec<f64>,
}

impl Piece {
    /// The piece from `from` to `to` with its middle `mid`, each with its row.
    fn through(
        (from, left): (Time, &[Finite]),
        (mid, row): (Time, &[Finite]),
        (to, right): (Time, &[Finite]),
    ) -> Piece {
        let share = (mid.as_ps() - from.as_ps()) as f64 / (to.as_ps() - from.as_ps()) as f64;
        let departs = (left.iter().zip(row).zip(right))
            .map(|((l, m), r)| m.get() - (l.get() + share * (r.get() - l.get())))
            .collect();
        Piece {
            from,
            to,
            share,
            departs,
        }
    }

    /// Column `c` on the piece's parabola at `s` of it, between its ends `l` and `r`.
    fn at(&self, c: usize, (l, r): (f64, f64), s: f64) -> f64 {
        let bow = self.departs[c] / (self.share * (1.0 - self.share));
        l + s * (r - l) + bow * s * (1.0 - s)
    }

    /// How far column `c`'s parabola turns past the least and the greatest of its `rows`, its
    /// ends and its middle, inside the piece, where the envelope reads only the rows.
    fn turns_past(&self, c: usize, (l, m, r): (f64, f64, f64)) -> f64 {
        let bow = self.departs[c] / (self.share * (1.0 - self.share));
        if bow == 0.0 {
            return 0.0;
        }
        let s = (r - l + bow) / (2.0 * bow);
        if !(0.0..=1.0).contains(&s) {
            return 0.0;
        }
        let turn = self.at(c, (l, r), s);
        (turn - l.max(m).max(r))
            .max(l.min(m).min(r) - turn)
            .max(0.0)
    }
}

/// What a step's pieces took besides the trapezoid through their rows.
struct Taken {
    correction: Vec<f64>,
    parabolas: Vec<Piece>,
}

impl Taken {
    /// `piece` takes the parabola through its ends and its middle, which integrates past their
    /// chord by its departure there over `6 share (1 - share)`, in its unit times seconds.
    fn take(&mut self, piece: Piece) {
        let len = (piece.to.as_ps() - piece.from.as_ps()) as f64 / 1e12;
        let weight = len / (6.0 * piece.share * (1.0 - piece.share));
        for (sum, departs) in self.correction.iter_mut().zip(&piece.departs) {
            *sum += departs * weight;
        }
        self.parabolas.push(piece);
    }
}

/// The picosecond halfway from `from` to `to`, half of one early on an odd length.
fn middle(from: u64, to: u64) -> u64 {
    from + (to - from) / 2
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

    /// How many terms [`Self::integrals_to`] sums at most: a trapezoid between each two rows,
    /// the step's ends included, and each piece's parabola.
    #[cfg(feature = "island-check")]
    pub(crate) fn terms(&self) -> usize {
        self.rows.len() + 1 + self.pieces.len()
    }

    /// Each column's integral from the step's `start` row to `at`, inside the step or at its
    /// `end`, in its unit times picoseconds: the line through the rows, and the parabola of
    /// each piece that took one, up to `at`. A stop inside the step reads this, so its integral
    /// and the landing's lie on one curve, and an interval between two stops reads that
    /// curve's own error over it. Taken to `end`, it is the landing's.
    pub(crate) fn integrals_to(
        &self,
        start: (Time, &[Finite]),
        end: (Time, &[Finite]),
        at: Time,
    ) -> Vec<f64> {
        let at = at.as_ps();
        let mut sum = vec![0.0; start.1.len()];
        let rows = (self.rows.iter()).map(|(t, row)| (*t, &row[..]));
        let mut left = (start.0.as_ps(), start.1);
        for (t, row) in rows.chain([end]) {
            let right = t.as_ps();
            if left.0 >= at {
                break;
            }
            // How far into the piece `at` stands, and the piece's length, in ps.
            let (into, len) = ((at.min(right) - left.0) as f64, (right - left.0) as f64);
            for (c, sum) in sum.iter_mut().enumerate() {
                let (l, r) = (left.1[c].get(), row[c].get());
                *sum += into * (l + 0.5 * (r - l) * into / len);
            }
            left = (right, row);
        }
        for piece in &self.pieces {
            let (from, to) = (piece.from.as_ps(), piece.to.as_ps());
            if from >= at {
                continue;
            }
            let (into, len) = ((at.min(to) - from) as f64, (to - from) as f64);
            // The parabola leaves the chord by `departs s (len - s) / (share (1 - share) len^2)`
            // at `s` into the piece.
            let over = (len * into * into / 2.0 - into * into * into / 3.0)
                / (piece.share * (1.0 - piece.share) * len * len);
            for (sum, departs) in sum.iter_mut().zip(&piece.departs) {
                *sum += departs * over;
            }
        }
        sum
    }
}

/// What a step's rows found: the rows, a watch that flipped at a row, with that row's solve, or
/// that its readers cannot take the step, as the module says.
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
    /// Its row, `None` where a value is not finite.
    pub(crate) row: Option<&'a [Finite]>,
    pub(crate) bars: &'a Bars,
    pub(crate) budget: u32,
}

/// One row read inside a step.
enum Read {
    Row(Vec<Finite>),
    Flipped(Converged),
    Failed,
}

/// The rows inside the island's step `step`, as the module says, and the responses they read.
/// The responses are taken on `solver` when `fresh`, where the last system it solved is the
/// landing's, and otherwise on the step solved again. With `watch`, a row whose watch flips
/// ends the search.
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
        row: landing,
        bars,
        budget,
    } = step;
    let rail = &circuit.rail;
    let h = at.as_ps() - from.at.as_ps();
    let next = (&converged.iterate.solution, &converged.moved[..]);
    let start = (from.at, &from.iterate.solution);
    let found = rail.inside(&from.island, start, h, next, (stores, &from.ranges));
    let mut bent = found.bent;
    let responses = match fresh {
        true => rail.responses(solver, circuit.layout.size()),
        false => responses_again(circuit, solver, from, cores, (at, converged), budget),
    };
    let Some(landing) = landing else {
        return (Found::Rows(RowsInside::default()), responses);
    };
    let found = 'rows: {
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
        let ends = (&from.iterate.solution, &converged.iterate.solution);
        let mut solved = 0;
        let mut read = |inner: Time, state: &[f64]| -> Read {
            let share = (inner.as_ps() - from.at.as_ps()) as f64 / h as f64;
            let flips = |x: &Solution| circuit.watches.levels(x, Some(&from.levels)) != from.levels;
            let linear = (responses.as_ref()).and_then(|r| rail.linear_row(r, ends, share, state));
            let linear = linear.map(|x| match laws.as_mut() {
                Some(laws) => laws.hold(x, 1.0 - share),
                None => (true, x),
            });
            let x = match linear {
                Some((true, x)) if !(watch && flips(&x)) => {
                    stats.inside_rows += 1;
                    #[cfg(test)]
                    if tests::watching() {
                        let newton =
                            step_again(circuit, solver, from, cores, inner, converged, budget);
                        tests::against_newton(&newton, &x);
                    }
                    x
                }
                _ => {
                    solved += 1;
                    if solved > MOST_SOLVED {
                        return Read::Failed;
                    }
                    let (row, solves) = solve_inside(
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
                    match row {
                        Some(row) if watch && flips(&row.iterate.solution) => {
                            return Read::Flipped(row);
                        }
                        Some(row) => row.iterate.solution,
                        None => return Read::Failed,
                    }
                }
            };
            match observe::row(circuit, columns, &x, inner, Side::Before) {
                Ok(row) => Read::Row(row),
                Err(_) => Read::Failed,
            }
        };
        // Every row the readers take, the step's ends first.
        let mut points: Vec<(Time, Vec<Finite>)> = Vec::with_capacity(found.at.len() + 2);
        points.push((
            from.at,
            from.restart_row.as_ref().unwrap_or(&from.row).clone(),
        ));
        points.push((at, landing.to_vec()));
        for (&inner, state) in found.at.iter().zip(&found.states) {
            match read(inner, state) {
                Read::Row(row) => points.push((inner, row)),
                Read::Flipped(solved) => break 'rows Found::Flipped(inner, solved),
                Read::Failed => break 'rows Found::Refused,
            }
        }
        let bar = bars.with([&points[0].1[..], &points[1].1[..]]);
        // The rows at `times`, each read from the members' closed form there.
        let mut read_at = |times: &[u64]| -> Result<Vec<Vec<Finite>>, Found> {
            let into: Vec<u64> = times.iter().map(|t| t - from.at.as_ps()).collect();
            let Some(states) = rail.states_at(&from.island, start.1, h, next.0, &into) else {
                return Err(Found::Refused);
            };
            (times.iter().zip(&states))
                .map(|(&t, state)| match read(Time::from_ps(t), state) {
                    Read::Row(row) => Ok(row),
                    Read::Flipped(solved) => Err(Found::Flipped(Time::from_ps(t), solved)),
                    Read::Failed => Err(Found::Refused),
                })
                .collect()
        };
        // Each column's rounding, read once where some column first stands past its bar. A
        // capacitor's current reads its companion's conductance, at most the trapezoid's
        // `2 / h`, times its voltage's last place, which grows as the step shrinks: a 100 nF
        // rail at 3.3 V reads 24 pW in its power on a 6 ps step.
        let mut rounding: Option<Vec<f64>> = None;
        let companion = 2.0 / (h as f64 * 1e-12);
        let mut within = |apart: &[f64]| {
            if apart
                .iter()
                .zip(&bar)
                .all(|(d, bar)| d.abs() <= CHORD * bar)
            {
                return true;
            }
            let rounding = rounding.get_or_insert_with(|| {
                let landed = &converged.iterate.solution;
                let bits = last_bits(circuit, (columns, stores), landed, at, (ULPS, companion));
                let states = (responses.as_ref())
                    .map(|r| state_bits((circuit, columns), r, landed, at, ULPS));
                let states = states.unwrap_or_else(|| vec![0.0; bits.len()]);
                (bits.iter().zip(&states))
                    .map(|(a, b)| 2.0 * a.max(*b))
                    .collect()
            });
            (apart.iter().zip(&bar).zip(rounding.iter()))
                .all(|((d, bar), rounding)| d.abs() <= CHORD * bar + rounding)
        };
        let mut order: Vec<usize> = (0..points.len()).collect();
        order.sort_by_key(|&k| points[k].0);
        // Each piece between two rows, with its middle's row once read.
        let mut open: Vec<(usize, usize, Option<Vec<Finite>>)> = (order.windows(2))
            .map(|pair| (pair[0], pair[1], None))
            .collect();
        let mut taken = Taken {
            correction: vec![0.0; bar.len()],
            parabolas: Vec::new(),
        };
        let mut reads = points.len() - 2;
        let ps = |k: usize, points: &[(Time, Vec<Finite>)]| points[k].0.as_ps();
        while !open.is_empty() {
            open.retain(|&(a, b, _)| ps(b, &points) - ps(a, &points) >= 2);
            let wanted: Vec<u64> = (open.iter())
                .filter(|(.., row)| row.is_none())
                .map(|&(a, b, _)| middle(ps(a, &points), ps(b, &points)))
                .collect();
            reads += wanted.len();
            if reads > MOST_ROWS {
                break 'rows Found::Refused;
            }
            let mut got = match read_at(&wanted) {
                Ok(rows) => rows.into_iter(),
                Err(found) => break 'rows found,
            };
            let pieces: Vec<(usize, usize, Vec<Finite>)> = (open.drain(..))
                .map(|(a, b, row)| (a, b, row.unwrap_or_else(|| got.next().expect("a row each"))))
                .collect();
            for (a, b, row) in pieces {
                let (from_ps, to_ps) = (ps(a, &points), ps(b, &points));
                let mid = middle(from_ps, to_ps);
                let (left, right) = (&points[a].1, &points[b].1);
                let piece = Piece::through(
                    (points[a].0, left),
                    (Time::from_ps(mid), &row),
                    (points[b].0, right),
                );
                if within(&piece.departs) {
                    taken.take(piece);
                    continue;
                }
                // A piece that bends past its chord keeps its middle's row, and each half takes
                // the parabola through its ends and its quarter where the parabola through the
                // piece's ends and middle holds both quarters and no half hides a turn past its
                // rows. Otherwise each half is read the same way, its quarter its middle.
                let m = points.len();
                bent = true;
                if to_ps - from_ps < 4 {
                    points.push((Time::from_ps(mid), row));
                    open.extend([(a, m, None), (m, b, None)]);
                    continue;
                }
                let quarters = [middle(from_ps, mid), middle(mid, to_ps)];
                reads += 2;
                if reads > MOST_ROWS {
                    break 'rows Found::Refused;
                }
                let [first, second]: [Vec<Finite>; 2] = match read_at(&quarters) {
                    Ok(rows) => rows.try_into().expect("two rows"),
                    Err(found) => break 'rows found,
                };
                let holds = |quarter: &[Finite], at: u64| {
                    let s = (at - from_ps) as f64 / (to_ps - from_ps) as f64;
                    let apart: Vec<f64> = (0..bar.len())
                        .map(|c| quarter[c].get() - piece.at(c, (left[c].get(), right[c].get()), s))
                        .collect();
                    apart
                };
                let (first_apart, second_apart) =
                    (holds(&first, quarters[0]), holds(&second, quarters[1]));
                let mid_at = Time::from_ps(mid);
                let halves = [
                    Piece::through(
                        (points[a].0, left),
                        (Time::from_ps(quarters[0]), &first),
                        (mid_at, &row),
                    ),
                    Piece::through(
                        (mid_at, &row),
                        (Time::from_ps(quarters[1]), &second),
                        (points[b].0, right),
                    ),
                ];
                let turns = |half: &Piece, (l, r): (&[Finite], &[Finite]), quarter: &[Finite]| {
                    (0..bar.len()).any(|c| {
                        let ends = (l[c].get(), quarter[c].get(), r[c].get());
                        half.turns_past(c, ends) > CHORD * bar[c]
                    })
                };
                let fits = within(&first_apart)
                    && within(&second_apart)
                    && !turns(&halves[0], (left, &row), &first)
                    && !turns(&halves[1], (&row, right), &second);
                points.push((mid_at, row));
                match fits {
                    true => {
                        let [low, high] = halves;
                        taken.take(low);
                        taken.take(high);
                    }
                    false => open.extend([(a, m, Some(first)), (m, b, Some(second))]),
                }
            }
        }
        let corrected = !taken.parabolas.is_empty();
        let correction = taken.correction;
        let parabolas = taken.parabolas;
        points.swap_remove(1);
        points.swap_remove(0);
        points.sort_by_key(|(at, _)| *at);
        stats.island_steps += 1;
        stats.island_bent += u64::from(bent);
        stats.inside_corrected += u64::from(corrected);
        let rows = RowsInside {
            rows: points,
            bent,
            correction: corrected.then_some(correction),
            pieces: parabolas,
        };
        Found::Rows(rows)
    };
    (found, responses)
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

/// The last bits of each unknown a solve may leave off, in units in the last place.
pub(crate) const ULPS: f64 = 2.0;

/// One unit in the last place of `v`.
fn ulp(v: f64) -> f64 {
    f64::from_bits(v.abs().to_bits() + 1) - v.abs()
}

/// How far each column of the row at `x` at `at` moves when every unknown of `x` moves by
/// `ulps` in its last place: a column is known no better than the unknowns it is read from. A
/// capacitor's current, which a solve reads as its companion's conductance times its ends'
/// voltages, moves by `ulps` times that conductance, `conductance` times its capacitance, times
/// their last place.
pub(crate) fn last_bits(
    circuit: &Circuit,
    (columns, stores): (&Columns, &Stores),
    x: &Solution,
    at: Time,
    (ulps, conductance): (f64, f64),
) -> Vec<f64> {
    let mut last: Vec<f64> = x.components().iter().map(|&v| ulp(v)).collect();
    for (branch, farad, volts) in stores.capacitors(x) {
        last[branch] = last[branch].max(farad * conductance * ulp(volts));
    }
    let x = x.components();
    most_moved((circuit, columns), x, at, x.len(), |signs| {
        let moved =
            (x.iter().zip(&last).zip(signs)).map(|((v, last), sign)| v + sign * ulps * last);
        Some(Solution::from(moved.collect::<Vec<f64>>()))
    })
}

/// How far each column of the row at `x` at `at` moves when each member's state moves by
/// `ulps` in its last place and the rest of the solution answers it along `responses`. A row
/// inside a step reads its members' closed form, known no better than its last place, and a
/// member behind 50 mohm moves a source's current 20 A per volt of it.
fn state_bits(
    (circuit, columns): (&Circuit, &Columns),
    responses: &Responses,
    x: &Solution,
    at: Time,
    ulps: f64,
) -> Vec<f64> {
    let rail = &circuit.rail;
    let state = rail.states(x);
    most_moved(
        (circuit, columns),
        x.components(),
        at,
        state.len(),
        |signs| {
            let moved = (state.iter().zip(signs)).map(|(&v, sign)| v + sign * ulps * ulp(v));
            rail.linear_row(responses, (x, x), 1.0, &moved.collect::<Vec<f64>>())
        },
    )
}

/// How far each column of the row at `x` at `at` moves under `moved`, which moves `n` inputs
/// each by its own amount, as far as their sign pattern can move it. Each pattern flips the sign
/// on the inputs whose index has one bit set, so any two inputs move apart in one of them.
fn most_moved(
    (circuit, columns): (&Circuit, &Columns),
    x: &[f64],
    at: Time,
    n: usize,
    moved: impl Fn(&[f64]) -> Option<Solution>,
) -> Vec<f64> {
    let x = Solution::from(x.to_vec());
    let Ok(row) = observe::row(circuit, columns, &x, at, Side::Before) else {
        return vec![0.0; columns.refs().len()];
    };
    let mut most = vec![0.0f64; row.len()];
    let bits = usize::BITS - n.leading_zeros();
    for bit in 0..=bits {
        let signs: Vec<f64> = (0..n)
            .map(|k| match bit < bits && k >> bit & 1 == 1 {
                true => -1.0,
                false => 1.0,
            })
            .collect();
        let Some(x) = moved(&signs) else {
            continue;
        };
        if let Ok(read) = observe::row(circuit, columns, &x, at, Side::Before) {
            for ((most, a), b) in most.iter_mut().zip(&read).zip(&row) {
                *most = most.max((a.get() - b.get()).abs());
            }
        }
    }
    most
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
