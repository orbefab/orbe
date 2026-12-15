//! The `island-check` debug feature: each step the rail island takes, taken again in plain BDF2
//! steps on a scratch solver with the drive the step was solved with, and every reading of the
//! step compared. Where a reading differs by more than it may, [`FINE`] equal steps take the
//! step once more, and the run panics unless the island reads no further from them than plain
//! BDF2 does, or than the bound.
//!
//! The readings are each member's state at the landing, each column's least and greatest value
//! over the rows the envelope folds, each column's integral over the step and over each
//! interval between the run's stops inside it, each current or power rating's
//! largest sample and its filter's reading after the step, and each watch's level, which must
//! not flip inside a step the island lands with every level where it started.

use orbe_model::Time;

use crate::active;
use crate::chip;
use crate::finite::Finite;
use crate::lte::{self, Past, Stores};
use crate::mna::{Solution, Solver};

use crate::newton::{Circuit, Side};
use crate::observe::{self, Columns};
use crate::ratings::Ratings;
use crate::step::Plan;

use super::island_rows::{RowsInside, SPAN, ULPS, floor, last_bits};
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

/// The share of its limit by which a rating's largest sample over a step, or its filter's
/// reading after it, may differ: a tenth of the 3 significant digits a rating is judged to.
const RATING: f64 = 1e-4;

/// The share of a reading's own size it may differ by in rounding, summed over many rows.
const ROUNDING: f64 = 1e-10;

/// The most a capacitor's companion conductance may be, over its capacitance, in either solve
/// of a step of `total` ps, `h` seconds: the island's at most the trapezoid's `2 / h`, and
/// BDF2's `1.5 / h` on each of the equal steps, at most one a picosecond.
fn companion(total: u64, h: f64) -> f64 {
    (2.0_f64).max(1.5 * FINE.min(total) as f64) / h
}

/// What the island's step fed its readers.
pub(super) struct Fed<'a> {
    pub(super) circuit: &'a Circuit,
    pub(super) columns: &'a Columns,
    pub(super) solver: &'a Solver,
    pub(super) stores: &'a Stores,
    pub(super) from: &'a Accepted,
    pub(super) cores: &'a [active::Core],
    pub(super) to: &'a Landing,
    /// The rows inside the step the readers took, whether it bent, and what each column's
    /// integral took besides the trapezoid through them.
    pub(super) inside: &'a RowsInside,
    /// The ratings before the step, and after it took the step's rows.
    pub(super) ratings: (&'a Ratings, &'a Ratings),
    pub(super) held: &'a mut Held,
    /// The run's grid, the stops its integrals are read at.
    pub(super) grid: u64,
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
        inside: rows_inside,
        ratings: (before, after),
        held,
        grid,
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
        to.at,
        &mut solver,
        (max_step, budget),
    ) else {
        return;
    };
    let (inside, bent) = (&rows_inside.rows[..], rows_inside.bent);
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
    for (area, by) in
        (island.area.iter_mut()).zip(rows_inside.correction.as_deref().unwrap_or_default())
    {
        *area += by;
    }
    let step = (circuit, (columns, stores), from, cores);
    stops(
        step,
        (to, rows_inside, &plain.rows),
        grid,
        &mut solver,
        held,
        budget,
    );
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
            to.at,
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
    let h = (to.at.as_ps() - from.at.as_ps()) as f64 * 1e-12;
    // A value is known to the last bits of its unknowns, a capacitor's current through the
    // larger of the two solves' companions. An integral is known to each end's last bits over
    // the step, and a capacitor current's, which is the charge `C (v1 - v0)`, to `C` times its
    // voltage's last place. The fine run's integral may drift by one last place of its states
    // on each of its steps, as [`stops`] says.
    let lsb = |ulps: f64, conductance: f64| {
        let bits = |x: &Solution, at: Time| {
            last_bits(circuit, (columns, stores), x, at, (ulps, conductance))
        };
        (bits(&from.iterate.solution, from.at).iter())
            .zip(&bits(&landed.iterate.solution, to.at))
            .map(|(a, b)| a.max(*b))
            .collect::<Vec<f64>>()
    };
    let (last, charge) = (lsb(ULPS, companion(total, h)), lsb(ULPS, 1.0 / h));
    let drift = lsb(1.0, FINE.min(total) as f64 / h);
    for apart in apart {
        let column = match apart.pick {
            Pick::Least(c) => Some((c, 0, truth.least[c], 1.0)),
            Pick::Most(c) => Some((c, 1, truth.most[c], 1.0)),
            Pick::Area(c) => Some((c, 2, truth.area[c], h)),
            _ => None,
        };
        let known = (reads(apart.pick, &truth) - reads(apart.pick, &rough)).abs();
        if let Some((c, k, fine_value, per)) = column {
            let known = known
                + match apart.pick {
                    Pick::Area(_) => (charge[c] + drift[c]) * per,
                    _ => last[c],
                };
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

/// The most stops inside one step the check reads. A step with more reads that many, spread
/// evenly over them.
const MOST_STOPS: usize = 64;

/// The run's stops inside the island's step, one each `grid` ps, read as a live session reads
/// one, [`probe`]: each column's integral from one stop to the next, the step's ends included,
/// is what a run's integrals read over a grid interval. It is held to the column's bar over the
/// interval, against Simpson's rule through rows solved at the interval's ends and middle, and
/// where the two differ, against [`FINE`] equal steps over the step, or within [`AGREE`] times
/// as far from them as `plain`'s rows read it, as [`check`] holds the step. A store the island
/// does not take is stepped by BDF2 inside the island's step as plain BDF2 steps it, to its own
/// tolerance: a Nano's reset capacitor, 100 nF from DTR to RESET, decays over 1 ms, and BDF2
/// lands a step of 1 ms on it 0.9 uV from the equal steps, 40 times the bar of a RESET that
/// spans 21 uV. A stop whose step does not converge leaves the step unchecked.
fn stops(
    step: Over<'_>,
    (landing, inside, plain): (&Landing, &RowsInside, &[(Time, Vec<Finite>)]),
    grid: u64,
    solver: &mut Solver,
    held: &mut Held,
    budget: u32,
) {
    let (circuit, (columns, stores), from, cores) = step;
    let to = landing.at;
    let (start, end) = (from.at.as_ps(), to.as_ps());
    let first = (start / grid + 1) * grid;
    let mut times: Vec<u64> = (first..end).step_by(grid as usize).collect();
    if times.len() > MOST_STOPS {
        let n = times.len();
        times = (0..MOST_STOPS).map(|k| times[k * n / MOST_STOPS]).collect();
    }
    if times.is_empty() {
        return;
    }
    let begin = from.restart_row.as_ref().unwrap_or(&from.row);
    let n = begin.len();
    let read = |at: u64| {
        let ends = ((from.at, &begin[..]), (to, &landing.row[..]));
        probe(step, (inside, ends), Time::from_ps(at), solver, budget)
    };
    // Each stop's row and each column's integral since `from`, the step's ends included.
    let mut points = vec![(start, begin.clone(), vec![0.0; n])];
    for &at in &times {
        let Some((row, area)) = read(at) else {
            return;
        };
        points.push((at, row, area));
    }
    let area = inside.integrals_to((from.at, begin), (to, &landing.row), to);
    let area = area.iter().map(|a| a / 1e12).collect();
    points.push((end, landing.row.clone(), area));
    let refs = columns.refs();
    let bar = |c: usize| SPAN * held.span(c) + floor(&refs[c]);
    // Each interval and column whose integral the island reads further from Simpson's rule
    // than the bar, with the island's integral.
    let mut apart = Vec::new();
    for (p, pair) in points.windows(2).enumerate() {
        let ((a, left, before), (b, right, after)) = (&pair[0], &pair[1]);
        let len = (b - a) as f64 / 1e12;
        let middle = match b - a >= 2 {
            true => match read(a + (b - a) / 2) {
                Some((row, _)) => Some(row),
                None => return,
            },
            false => None,
        };
        for c in 0..n {
            let (l, r) = (left[c].get(), right[c].get());
            let rule = match &middle {
                Some(m) => len / 6.0 * (l + 4.0 * m[c].get() + r),
                None => len * 0.5 * (l + r),
            };
            let island = after[c] - before[c];
            // The island's integral over the interval is the difference of two sums since the
            // step's start, each rounded once on each of its terms.
            let sums = inside.terms() as f64 * f64::EPSILON * (before[c].abs() + after[c].abs());
            let rounding = ROUNDING * island.abs().max(rule.abs()) + sums;
            if (island - rule).abs() > bar(c) * len + rounding {
                apart.push((p, c, island, sums));
            }
        }
    }
    if apart.is_empty() {
        return;
    }
    let run = |steps, solver: &mut Solver| {
        equal(
            circuit,
            (columns, stores),
            from,
            cores,
            to,
            solver,
            (steps, budget),
        )
    };
    let (Some(fine), Some(coarse)) = (run(FINE, solver), run(COARSE, solver)) else {
        return;
    };
    let at = |rows: &[(Time, Vec<Finite>)]| {
        let times: Vec<u64> = points.iter().map(|(at, ..)| *at).collect();
        intervals((from.at, begin), rows, &times)
    };
    let (truth, rough, plain) = (at(&fine.rows), at(&coarse.rows), at(plain));
    let landing = &fine.end;
    // Each of the fine run's steps, `fine_h` seconds, rounds its states to their last place and
    // carries that into the next step.
    let fine_h = (end - start) as f64 / FINE.min(end - start) as f64 / 1e12;
    for (p, c, island, sums) in apart {
        let (a, b) = (points[p].0, points[p + 1].0);
        let len = (b - a) as f64 / 1e12;
        let (fine_value, rough_value) = (truth[p + 1][c], rough[p + 1][c]);
        let plain = plain[p + 1][c];
        // A capacitor current's integral over the interval is its charge, which the island's
        // ends know to `C` times their voltage's last place. The fine run's may drift by that
        // much on each of its steps in the interval: a 200 uF rail at 48 V that moves 1.7 of
        // its last places on each step of 50 ps drifts 0.36 of one a step.
        let bits = |x: &Solution, at: Time, (ulps, h): (f64, f64)| {
            last_bits(circuit, (columns, stores), x, at, (ulps, 1.0 / h))[c] * len
        };
        let charge =
            bits(&from.iterate.solution, from.at, (ULPS, len)).max(bits(landing, to, (ULPS, len)));
        let drift = bits(&from.iterate.solution, from.at, (1.0, fine_h)).max(bits(
            landing,
            to,
            (1.0, fine_h),
        ));
        let known = (fine_value - rough_value).abs() + charge + drift + sums;
        let island_off = (island - fine_value).abs();
        let plain_off = (plain - fine_value).abs();
        if island_off <= AGREE * plain_off + known {
            continue;
        }
        let rounding = ROUNDING * island.abs().max(fine_value.abs());
        let excess = (island_off - rounding - known) / len - floor(&refs[c]);
        let worst = &mut held.worst[c][2];
        if worst.as_ref().is_none_or(|(was, _)| excess > *was) {
            let what = format!(
                "the island's step from {:?} to {to:?} reads integral {:?} over the interval \
                 from {a} ps to {b} ps {island}, {island_off} from {FINE} equal steps' \
                 {fine_value}, where plain BDF2 reads {plain}",
                from.at, refs[c],
            );
            *worst = Some((excess, what));
        }
    }
}

/// The island's reading at a stop `at` inside its step from `from`, as a live session takes
/// it, [`super::Session::island_probe`]: its row there, solved on the step to `at`, and each
/// column's integral since `from`, in its unit times seconds, that the step's rows `inside`
/// read up to `at`, between the step's `ends`. `None` where the step to `at` does not converge.
fn probe(
    (circuit, (columns, _), from, cores): Over<'_>,
    (inside, (start, end)): (&RowsInside, Ends<'_>),
    at: Time,
    solver: &Solver,
    budget: u32,
) -> Option<(Vec<Finite>, Vec<f64>)> {
    let mut scratch = solver.scratch();
    let total = at.as_ps() - from.at.as_ps();
    let converged = attempt(
        circuit,
        &mut scratch,
        from,
        cores,
        total,
        &from.iterate,
        Formula::STEP,
        budget,
    )
    .ok()?;
    let values = observe::row(
        circuit,
        columns,
        &converged.iterate.solution,
        at,
        Side::Before,
    );
    let area = inside.integrals_to(start, end, at);
    Some((values.ok()?, area.iter().map(|a| a / 1e12).collect()))
}

/// Each column's integral of the line through `rows` after `start`, in its unit times seconds,
/// over each interval up to each of `times`, from `start` or the time before, earliest first,
/// none past the last row. Each is summed over its own interval, not read as the difference of
/// two sums since `start`, so it carries the rounding of its own rows alone.
fn intervals(
    start: (Time, &[Finite]),
    rows: &[(Time, Vec<Finite>)],
    times: &[u64],
) -> Vec<Vec<f64>> {
    let mut area = vec![0.0; start.1.len()];
    let mut out = Vec::with_capacity(times.len());
    let mut times = times.iter().peekable();
    let mut left = (start.0.as_ps(), start.1);
    for (at, row) in rows {
        let right = at.as_ps();
        // Where the interval since the last time starts inside this row's piece.
        let mut since = left.0;
        while let Some(&&t) = times.peek()
            && t <= right
        {
            let span = (right - left.0).max(1) as f64;
            let line = |c: usize, t: u64| {
                let (l, r) = (left.1[c].get(), row[c].get());
                l + (t - left.0) as f64 / span * (r - l)
            };
            let h = (t - since) as f64 / 1e12;
            let piece = (area.iter().enumerate())
                .map(|(c, area)| area + h * 0.5 * (line(c, since) + line(c, t)))
                .collect();
            out.push(piece);
            area.iter_mut().for_each(|a| *a = 0.0);
            since = t;
            times.next();
        }
        let h = (right - since) as f64 / 1e12;
        let span = (right - left.0).max(1) as f64;
        for (c, area) in area.iter_mut().enumerate() {
            let (l, r) = (left.1[c].get(), row[c].get());
            let from = l + (since - left.0) as f64 / span * (r - l);
            *area += h * 0.5 * (from + r);
        }
        left = (right, row);
    }
    while times.next().is_some() {
        out.push(std::mem::take(&mut area));
        area = vec![0.0; start.1.len()];
    }
    out
}

/// A step's start and landing: each one's time and row.
type Ends<'a> = ((Time, &'a [Finite]), (Time, &'a [Finite]));

/// What a step is taken over: the circuit, its columns and stores, the accepted point it starts
/// from, and the cores.
type Over<'a> = (
    &'a Circuit,
    (&'a Columns, &'a Stores),
    &'a Accepted,
    &'a [active::Core],
);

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
/// is, as the session would have stepped it with no island, [`plain_steps`]. `None`
/// where a step of 1 ps cannot converge or is over its tolerance.
fn plain(
    circuit: &Circuit,
    (columns, stores): (&Columns, &Stores),
    from: &Accepted,
    cores: &[active::Core],
    to: Time,
    solver: &mut Solver,
    (max_step, budget): (u64, u32),
) -> Option<Run> {
    let mut run = Run {
        rows: Vec::new(),
        end: from.iterate.solution.clone(),
        flipped: false,
        made: 1.0,
    };
    let (end, made) = plain_steps(
        (circuit, stores),
        from,
        cores,
        to,
        solver,
        (max_step, budget),
        |at, x| landed(&mut run, circuit, columns, from, (at, x)),
    )?;
    run.end = end;
    run.made += made;
    Some(run)
}

/// The island's step taken again in `steps` equal plain BDF2 steps, or one per picosecond of a
/// shorter step. `None` where one cannot converge.
fn equal(
    circuit: &Circuit,
    (columns, stores): (&Columns, &Stores),
    from: &Accepted,
    cores: &[active::Core],
    to: Time,
    solver: &mut Solver,
    (steps, budget): (u64, u32),
) -> Option<Run> {
    let total = to.as_ps() - from.at.as_ps();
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

/// Plain BDF2 for every store, the rail island's too.
const PLAIN: Formula = Formula {
    euler: false,
    plain: true,
};

/// The step from `from` to `to` taken in plain BDF2 steps on `solver`, each held to its
/// tolerance as every step is, as the session would have stepped it with no island: from a
/// restart's first step after an edge, and otherwise from the whole step, which its error cuts.
/// `landed` takes each landing, and ends the steps with `None`. Gives the last solution and the
/// sum of the steps' errors over their tolerances. `None` where a step of 1 ps cannot converge
/// or is over its tolerance.
fn plain_steps(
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
