//! The `island-check` debug feature: each step the rail island takes, taken again in plain BDF2
//! steps on a scratch solver with the drive the step was solved with, and every reading of the
//! step compared. Where a reading differs by more than it may, [`FINE`] equal steps take the
//! step once more, and the run panics unless the island reads no further from them than plain
//! BDF2 does, or than the bound.
//!
//! The readings are each member's state at the landing, each column's least and greatest value
//! over the rows the envelope folds, each column's integral, each current or power rating's
//! largest sample and its filter's reading after the step, and each watch's level, which must
//! not flip inside a step the island lands with every level where it started.

use orbe_model::Time;

use crate::active;
use crate::chip;
use crate::finite::Finite;
use crate::lte::{self, Past, Stores};
use crate::mna::{Solution, Solver};
use crate::name::{Quantity, Ref};
use crate::newton::{ABSTOL, Circuit, Side, VNTOL};
use crate::observe::{self, Columns};
use crate::ratings::Ratings;
use crate::step::Plan;

use super::{Accepted, Formula, Landing, attempt};

/// How far apart the island's landing and plain BDF2's may be, over a member's tolerance and
/// per tolerance of error plain BDF2's steps estimate they made between them. Each of them is
/// held to its tolerance on its own step, and a chain of them adds up its errors, so it is
/// plain BDF2 that lands the further off the closed form. A reading the equal steps settle may
/// also be this many times as far from them as plain BDF2's.
const AGREE: f64 = 2.0;

/// The equal plain BDF2 steps that settle a step where the island and plain BDF2 disagree.
const FINE: u64 = 2000;

/// The equal steps of a second run, whose readings' distance from [`FINE`]'s says how well those
/// are known: a capacitor's current on a step of picoseconds reads the rounding of its voltage.
const COARSE: u64 = FINE / 4;

/// The share of a column's span over the run so far by which its least or greatest value over
/// a step, or its integral over the step per second of it, may differ: ten times the share of
/// its range the island holds a member's departure from its chord to, room for a column that is
/// a product of members, such as a power, which bends faster than either.
const SPAN: f64 = 1e-3;

/// The share of its limit by which a rating's largest sample over a step, or its filter's
/// reading after it, may differ: a tenth of the 3 significant digits a rating is judged to.
const RATING: f64 = 1e-4;

/// A floor on each column in its own unit, the bar a reading is held to: 1 nV, the voltage
/// Newton solves a node to, 1 pA, the current it solves a branch to, and 1 pW. A column that
/// has moved less than that over the run reads its solve's error. One floor of 1 nV on every
/// column let a current that missed by 10 nA of a 15 nA span pass.
fn floor(reference: &Ref) -> f64 {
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

/// The share of a reading's own size it may differ by in rounding, summed over many rows.
const ROUNDING: f64 = 1e-10;

/// The last bits of each unknown a solve may leave off, in units in the last place: one in the
/// island's solve and one in the equal steps'. A column read from unknowns far larger than
/// itself reads their rounding: a diode's current behind 0.01 ohm between two nodes near 400 V
/// moves in steps of 1.1e-11 A, past its 1 pA floor.
const ULPS: f64 = 2.0;

/// What the island's step fed its readers.
pub(super) struct Fed<'a> {
    pub(super) circuit: &'a Circuit,
    pub(super) columns: &'a Columns,
    pub(super) solver: &'a Solver,
    pub(super) stores: &'a Stores,
    pub(super) from: &'a Accepted,
    pub(super) cores: &'a [active::Core],
    pub(super) to: &'a Landing,
    /// The rows inside the step the readers took, and whether it bent.
    pub(super) inside: (&'a [(Time, Vec<Finite>)], bool),
    /// What each column's integral took besides the trapezoid through the rows, in its unit
    /// times seconds.
    pub(super) correction: Option<&'a [f64]>,
    /// The ratings before the step, and after it took the step's rows.
    pub(super) ratings: (&'a Ratings, &'a Ratings),
    pub(super) held: &'a mut Held,
    pub(super) max_step: u64,
    pub(super) budget: u32,
}

/// What the check keeps over a run: each column's least and greatest value, and for each of
/// its readings the furthest the island read from the equal steps, where plain BDF2 read
/// nearer them. A column's span is only known once the run ends, and a step early in it, where
/// the span is still small, may read far from it for a column that later swings wide. So a
/// column's readings are held to its span when the run ends, or when the session is dropped.
#[derive(Default)]
pub(crate) struct Held {
    spans: Vec<(f64, f64)>,
    /// By column, its least, greatest and integral: how far past its [`floor`] and [`ROUNDING`],
    /// per second of the step for an integral, and what it read.
    worst: Vec<[Option<(f64, String)>; 3]>,
}

impl Held {
    /// Widens each column's span to take `row`.
    pub(crate) fn widen(&mut self, row: &[Finite]) {
        if self.spans.is_empty() {
            self.spans = row.iter().map(|v| (v.get(), v.get())).collect();
            self.worst = vec![Default::default(); row.len()];
        }
        for ((lo, hi), v) in self.spans.iter_mut().zip(row) {
            *lo = lo.min(v.get());
            *hi = hi.max(v.get());
        }
    }

    fn span(&self, c: usize) -> f64 {
        self.spans[c].1 - self.spans[c].0
    }

    /// Panics unless each column's furthest reading is within [`SPAN`] of its span.
    pub(crate) fn settle(&mut self) {
        let mut over = Vec::new();
        for (c, worst) in std::mem::take(&mut self.worst).into_iter().enumerate() {
            for (excess, what) in worst.into_iter().flatten() {
                let bound = SPAN * self.span(c);
                if excess > bound {
                    over.push(format!(
                        "{what}, {} times the run's bound {bound}",
                        excess / bound
                    ));
                }
            }
        }
        assert!(over.is_empty(), "{}", over.join("\n"));
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.settle();
        }
    }
}

/// A run of steps over the island's step: the rows it landed on, its last solution, whether a
/// watch flipped on any of them, and the error its steps estimate they made, in tolerances.
struct Run {
    rows: Vec<(Time, Vec<Finite>)>,
    end: Solution,
    flipped: bool,
    made: f64,
}

/// What the readers read of one run.
struct Readings {
    least: Vec<f64>,
    most: Vec<f64>,
    area: Vec<f64>,
    peak: Vec<f64>,
    heat: Vec<Option<f64>>,
}

/// A reading that differs: what it is, the island's and plain BDF2's, and how far apart they may
/// be.
struct Apart {
    what: String,
    island: f64,
    plain: f64,
    bound: f64,
    /// Reads the same reading of the equal steps.
    pick: Pick,
}

#[derive(Clone, Copy)]
enum Pick {
    Least(usize),
    Most(usize),
    Area(usize),
    Peak(usize),
    Heat(usize),
    State,
    Flip,
}

/// Checks the island's step `fed.from` to `fed.to`, as the module says. A step either path took
/// only because 1 ps is taken whatever its error, a sub-step that cannot converge at 1 ps, an
/// equal step that cannot converge, or a step of 1 ps the two disagree on, leaves the step
/// unchecked.
pub(super) fn check(fed: Fed<'_>) {
    let Fed {
        circuit,
        columns,
        solver,
        stores,
        from,
        cores,
        to,
        inside: (inside, bent),
        correction,
        ratings: (before, after),
        held,
        max_step,
        budget,
    } = fed;
    if to.island.is_none_or(|(ratio, _)| ratio > 1.0) {
        return;
    }
    let mut solver = solver.scratch();
    let Some(plain) = plain(
        circuit,
        (columns, stores),
        from,
        cores,
        to,
        &mut solver,
        (max_step, budget),
    ) else {
        return;
    };
    let start = from.restart_row.as_ref().unwrap_or(&from.row);
    let island_rows: Vec<(Time, Vec<Finite>)> = inside
        .iter()
        .cloned()
        .chain([(to.at, to.row.clone())])
        .collect();
    held.widen(start);
    for (_, row) in island_rows.iter().chain(&plain.rows) {
        held.widen(row);
    }
    let chips = &from.chips;
    let start = (from.at, &start[..]);
    let mut island = Readings {
        heat: after.heats(),
        ..read(start, &island_rows, before, (cores, chips), bent)
    };
    for (area, by) in island.area.iter_mut().zip(correction.unwrap_or_default()) {
        *area += by;
    }
    let base = read(start, &plain.rows, before, (cores, chips), false);
    let h = (to.at.as_ps() - from.at.as_ps()) as f64 / 1e12;
    let limits = before.limits();
    let mut apart = Vec::new();
    let mut differ = |what: String, (island, plain): (f64, f64), bound: f64, pick: Pick| {
        let bound = bound + ROUNDING * island.abs().max(plain.abs());
        if (island - plain).abs() > bound {
            apart.push(Apart {
                what,
                island,
                plain,
                bound,
                pick,
            });
        }
    };
    let refs = columns.refs();
    for (c, reference) in refs.iter().enumerate() {
        let bound = SPAN * held.span(c) + floor(reference);
        let name = || format!("{reference:?}");
        differ(
            format!("least {}", name()),
            (island.least[c], base.least[c]),
            bound,
            Pick::Least(c),
        );
        differ(
            format!("greatest {}", name()),
            (island.most[c], base.most[c]),
            bound,
            Pick::Most(c),
        );
        differ(
            format!("integral {}", name()),
            (island.area[c], base.area[c]),
            bound * h,
            Pick::Area(c),
        );
    }
    for (k, &limit) in limits.iter().enumerate() {
        let bound = RATING * limit;
        differ(
            format!("rating {k} peak"),
            (island.peak[k], base.peak[k]),
            bound,
            Pick::Peak(k),
        );
        if let (Some(a), Some(b)) = (island.heat[k], base.heat[k]) {
            differ(format!("rating {k} filter"), (a, b), bound, Pick::Heat(k));
        }
    }
    let landed = &to.converged;
    let next = (&landed.iterate.solution, &landed.moved[..]);
    let off = |x: &Solution, truth: &Solution| {
        (circuit.rail).apart(stores, (x, truth), to.at, next, &from.ranges)
    };
    let (states, _) = off(&landed.iterate.solution, &plain.end);
    differ(
        "member states".into(),
        (states, 0.0),
        AGREE * plain.made,
        Pick::State,
    );
    // A watch that flips and flips back inside the step never reached the chips.
    let kept = !to.cut && to.levels == from.levels;
    differ(
        "a watch's level".into(),
        (0.0, f64::from(u8::from(kept && plain.flipped))),
        0.5,
        Pick::Flip,
    );
    let total = to.at.as_ps() - from.at.as_ps();
    // A step of 1 ps has no shorter steps to settle it.
    if apart.is_empty() || total == 1 {
        return;
    }
    let mut run = |steps| {
        equal(
            circuit,
            (columns, stores),
            from,
            cores,
            to,
            &mut solver,
            (steps, budget),
        )
    };
    let Some(fine) = run(FINE) else {
        return;
    };
    let truth = read(start, &fine.rows, before, (cores, chips), true);
    let reads = |pick: Pick, of: &Readings| match pick {
        Pick::Least(c) => of.least[c],
        Pick::Most(c) => of.most[c],
        Pick::Area(c) => of.area[c],
        Pick::Peak(k) => of.peak[k],
        Pick::Heat(k) => of.heat[k].unwrap_or(0.0),
        Pick::State | Pick::Flip => 0.0,
    };
    let Some(coarse) = run(COARSE) else {
        return;
    };
    let rough = read(start, &coarse.rows, before, (cores, chips), true);
    let lsb = |x: &Solution, at: Time| last_bits(circuit, columns, x, at);
    let last: Vec<f64> = (lsb(&from.iterate.solution, from.at).iter())
        .zip(&lsb(&landed.iterate.solution, to.at))
        .map(|(a, b)| a.max(*b))
        .collect();
    for apart in apart {
        let column = match apart.pick {
            Pick::Least(c) => Some((c, 0, truth.least[c], 1.0)),
            Pick::Most(c) => Some((c, 1, truth.most[c], 1.0)),
            Pick::Area(c) => Some((c, 2, truth.area[c], h)),
            _ => None,
        };
        let known = (reads(apart.pick, &truth) - reads(apart.pick, &rough)).abs();
        if let Some((c, k, fine_value, per)) = column {
            let known = known + last[c] * per;
            let island_off = (apart.island - fine_value).abs();
            if island_off <= AGREE * (apart.plain - fine_value).abs() + known {
                continue;
            }
            let rounding = ROUNDING * apart.island.abs().max(apart.plain.abs());
            let excess = (island_off - rounding - known) / per - floor(&refs[c]);
            let worst = &mut held.worst[c][k];
            if worst.as_ref().is_none_or(|(was, _)| excess > *was) {
                let what = format!(
                    "the island's step from {:?} to {:?}{} reads {} {}, {island_off} from {FINE} \
                     equal steps' {fine_value}, where plain BDF2 reads {}",
                    from.at,
                    to.at,
                    if bent { ", which bent," } else { "" },
                    apart.what,
                    apart.island,
                    apart.plain,
                );
                *worst = Some((excess, what));
            }
            continue;
        }
        let fine_value = match apart.pick {
            Pick::Least(_) | Pick::Most(_) | Pick::Area(_) => unreachable!("held above"),
            Pick::Peak(k) => truth.peak[k],
            Pick::Heat(k) => truth.heat[k].unwrap_or(0.0),
            Pick::State => {
                let (island, worst) = off(&landed.iterate.solution, &fine.end);
                let (plain_off, _) = off(&plain.end, &fine.end);
                assert!(
                    island <= plain_off.max(AGREE * plain.made),
                    "the island's step from {:?} to {:?} lands {island} of store {worst:?}'s \
                     tolerance from {FINE} equal steps, and plain BDF2's, whose steps made {} of \
                     it, {plain_off}",
                    from.at,
                    to.at,
                    plain.made,
                );
                continue;
            }
            Pick::Flip => {
                assert!(
                    !fine.flipped,
                    "a watch flipped and flipped back inside the island's step from {:?} to {:?}",
                    from.at, to.at,
                );
                continue;
            }
        };
        let island_off = (apart.island - fine_value).abs();
        let plain_off = (apart.plain - fine_value).abs();
        assert!(
            island_off <= (AGREE * plain_off).max(apart.bound) + known,
            "the island's step from {:?} to {:?}{} reads {} {}, {island_off} from {FINE} equal \
             steps' {fine_value}, known to {known}, where plain BDF2 reads {}, {plain_off} from \
             it, and the bound is {}",
            from.at,
            to.at,
            if bent { ", which bent," } else { "" },
            apart.what,
            apart.island,
            apart.plain,
            apart.bound,
        );
    }
}

/// How far each column moves when every unknown of `x` moves by [`ULPS`] in its last place,
/// as far as its sign pattern over the unknowns can move it: a column is known no better than
/// the unknowns it is read from. Each pattern flips the sign on the unknowns whose index has one
/// bit set, so any two unknowns move apart in one of them.
fn last_bits(circuit: &Circuit, columns: &Columns, x: &Solution, at: Time) -> Vec<f64> {
    let Ok(row) = observe::row(circuit, columns, x, at, Side::Before) else {
        return vec![0.0; columns.refs().len()];
    };
    let x = x.components();
    let mut most = vec![0.0f64; row.len()];
    let bits = usize::BITS - x.len().leading_zeros();
    for bit in 0..=bits {
        let moved: Vec<f64> = (x.iter().enumerate())
            .map(|(k, &v)| {
                let ulp = f64::from_bits(v.abs().to_bits() + 1) - v.abs();
                let sign = match bit < bits && k >> bit & 1 == 1 {
                    true => -1.0,
                    false => 1.0,
                };
                v + sign * ULPS * ulp
            })
            .collect();
        if let Ok(read) = observe::row(circuit, columns, &Solution::from(moved), at, Side::Before) {
            for ((most, a), b) in most.iter_mut().zip(&read).zip(&row) {
                *most = most.max((a.get() - b.get()).abs());
            }
        }
    }
    most
}

/// The readings of `rows` after `start`: each column's least and greatest value and its
/// trapezoid, each rating's largest sample, `start`'s included, and each sustained rating's reading after `before`
/// samples them, held over each span or, with `along`, on the line across it.
fn read(
    start: (Time, &[Finite]),
    rows: &[(Time, Vec<Finite>)],
    before: &Ratings,
    (cores, chips): (&[active::Core], &[chip::State]),
    along: bool,
) -> Readings {
    let n = start.1.len();
    let mut least: Vec<f64> = start.1.iter().map(|v| v.get()).collect();
    let mut most = least.clone();
    let mut area = vec![0.0; n];
    let mut ratings = before.clone();
    // The start row was sampled with the step before, and a run's first rows land nearer it.
    let mut peak = ratings.magnitudes(start.0, start.1, cores, chips);
    let mut left = (start.0, start.1);
    for (at, row) in rows {
        let h = (at.as_ps() - left.0.as_ps()) as f64;
        for c in 0..n {
            let v = row[c].get();
            least[c] = least[c].min(v);
            most[c] = most[c].max(v);
            area[c] += h * 0.5 * (left.1[c].get() + v) / 1e12;
        }
        for (peak, magnitude) in peak
            .iter_mut()
            .zip(ratings.magnitudes(*at, row, cores, chips))
        {
            *peak = peak.max(magnitude);
        }
        ratings.feed(*at, row, cores, chips, along);
        left = (*at, row);
    }
    Readings {
        least,
        most,
        area,
        peak,
        heat: ratings.heats(),
    }
}

/// The island's step taken again in plain BDF2 steps, each held to its tolerance as every step
/// is, as the session would have stepped it with no island: from the restart's first step after
/// an edge, and otherwise from the whole step, which its error cuts. `None` where a step of 1 ps
/// cannot converge or is over its tolerance.
fn plain(
    circuit: &Circuit,
    (columns, stores): (&Columns, &Stores),
    from: &Accepted,
    cores: &[active::Core],
    to: &Landing,
    solver: &mut Solver,
    (max_step, budget): (u64, u32),
) -> Option<Run> {
    let end = to.at.as_ps();
    let mut run = Run {
        rows: Vec::new(),
        end: from.iterate.solution.clone(),
        flipped: false,
        made: 1.0,
    };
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
        run.made += error.ratio;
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
        landed(
            &mut run,
            circuit,
            columns,
            from,
            (at.at, &at.iterate.solution),
        )?;
    }
    run.end = at.iterate.solution;
    Some(run)
}

/// The island's step taken again in `steps` equal plain BDF2 steps, or one per picosecond of a
/// shorter step. `None` where one cannot converge.
fn equal(
    circuit: &Circuit,
    (columns, stores): (&Columns, &Stores),
    from: &Accepted,
    cores: &[active::Core],
    to: &Landing,
    solver: &mut Solver,
    (steps, budget): (u64, u32),
) -> Option<Run> {
    let total = to.at.as_ps() - from.at.as_ps();
    let steps = steps.min(total);
    let mut run = Run {
        rows: Vec::new(),
        end: from.iterate.solution.clone(),
        flipped: false,
        made: 0.0,
    };
    let mut fine = from.clone();
    for n in 1..=steps {
        let step = from.at.as_ps() + total * n / steps - fine.at.as_ps();
        let converged = attempt(
            circuit,
            solver,
            &fine,
            cores,
            step,
            &fine.iterate,
            PLAIN,
            budget,
        )
        .ok()?;
        let past = std::mem::replace(&mut fine.past, Past::Start);
        fine.past = past.advance(fine.at, fine.iterate.solution.clone(), true);
        fine.ranges = fine.ranges.with(stores, &converged.iterate.solution);
        fine.at = Time::from_ps(fine.at.as_ps() + step);
        fine.iterate = converged.iterate;
        landed(
            &mut run,
            circuit,
            columns,
            from,
            (fine.at, &fine.iterate.solution),
        )?;
    }
    run.end = fine.iterate.solution;
    Some(run)
}

/// A step of `run` landed at `at` on `x`: its row, and whether a watch reads other than at the
/// island step's start.
fn landed(
    run: &mut Run,
    circuit: &Circuit,
    columns: &Columns,
    from: &Accepted,
    (at, x): (Time, &Solution),
) -> Option<()> {
    let row = observe::row(circuit, columns, x, at, Side::Before).ok()?;
    run.rows.push((at, row));
    run.flipped |= circuit.watches.levels(x, Some(&from.levels)) != from.levels;
    Some(())
}

/// Plain BDF2 for every store, the rail island's too.
const PLAIN: Formula = Formula {
    euler: false,
    plain: true,
};
