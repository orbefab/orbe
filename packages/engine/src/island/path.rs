//! A landed step's closed form, read inside the step.
//!
//! A column is `c(t) = u . x(t) + w . x'(t)` for fixed weights: a store's voltage, a capacitor's
//! current, or a sum of them. In the modal form each mode's share of `c'` is
//! `a e^(-l t) + b t phi1(-l t)`, which only rises or only falls, and `c''` is the plain sum
//! `sum g e^(-l t)`. So `c'` is monotone between the sign changes of `c''`, and those are found
//! exactly: by Rolle's theorem the sign changes of `sum g e^(-l t)` are separated by those of
//! `sum (l_0 - l) g e^(-l t)` over the other modes, down to two exponentials, whose one sign
//! change is a logarithm. Every extreme of `c` inside the step is then the one sign change of
//! `c'` on such a piece, and every crossing of a level the one on a piece between two extremes.
//!
//! The block form has no modes to read that from, so it samples `c'` at 64 equal cells and at
//! halvings of the first down to its ladder's last level, and takes each sign change between
//! samples. Two extremes inside one cell are not told apart there.
//!
//! Any other sign change is found by Newton's method on its bracket, kept inside it by
//! bisection, and then read at the picosecond on each side.
//!
//! A query refuses a column whose weights are not one finite number for each store, and any
//! reading that is not finite, with `None`.

use std::cell::{Cell, OnceCell};

use super::block::{Ladder, SAMPLED};
use super::modes::{self, Modes};
use super::{Lanes, Point, dense};

/// Where a root is taken to be found, in seconds.
const RESOLUTION: f64 = 1e-16;

/// A bracket halves at least every second iteration, so 64 halvings of a 20 ms step reach
/// 1e-21 s.
const MOST_ITERATIONS: usize = 128;

/// A column of the island: `state . x + slope . x'`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Column {
    pub(crate) state: Vec<f64>,
    pub(crate) slope: Vec<f64>,
}

impl Column {
    /// Store `i`'s state, a capacitor's voltage, of an island of `k` stores. `None` unless `i`
    /// is one of them.
    pub(crate) fn state(k: usize, i: usize) -> Option<Column> {
        (i < k).then(|| {
            let mut state = vec![0.0; k];
            state[i] = 1.0;
            Column {
                state,
                slope: vec![0.0; k],
            }
        })
    }

    /// Store `i`'s flow, a capacitor's current: its slope times its capacitance. `None` unless
    /// `i` is one of the stores.
    pub(crate) fn flow(farad: &[f64], i: usize) -> Option<Column> {
        (i < farad.len()).then(|| {
            let mut slope = vec![0.0; farad.len()];
            slope[i] = farad[i];
            Column {
                state: vec![0.0; farad.len()],
                slope,
            }
        })
    }
}

/// A column's highest or lowest value inside a step, at a whole picosecond from the step's
/// start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Extreme {
    pub(crate) at_ps: u64,
    pub(crate) value: f64,
    pub(crate) high: bool,
}

/// A landed step's closed form.
#[derive(Debug)]
pub(crate) struct Path<'s> {
    h_ps: u64,
    h: f64,
    form: Inner<'s>,
}

#[derive(Debug)]
enum Inner<'s> {
    Modes {
        modes: &'s Modes,
        /// Each mode's coordinate at the start, its first and second derivatives there, and
        /// the rate of its drive.
        y0: Vec<f64>,
        y1: Vec<f64>,
        y2: Vec<f64>,
        rate: Vec<f64>,
    },
    Block {
        a: &'s [f64],
        ladder: &'s Ladder,
        x0: Vec<f64>,
        s0: Vec<f64>,
        rate: Vec<f64>,
        samples: OnceCell<Vec<Sample>>,
    },
}

/// The block form's state at one sample: `x`, `x'`, `x''` and `x'''`.
#[derive(Debug)]
struct Sample {
    t: f64,
    derivatives: [Vec<f64>; 4],
}

/// A column read at one time: its value, rate and curvature.
type Reading = (f64, f64, f64);

/// Reads a column at a time in seconds, and keeps whether every reading was finite.
struct Reader<'c> {
    read: Box<dyn Fn(f64) -> Reading + 'c>,
    finite: Cell<bool>,
}

impl Reader<'_> {
    fn at(&self, t: f64) -> Reading {
        let reading = (self.read)(t);
        if ![reading.0, reading.1, reading.2]
            .iter()
            .all(|v| v.is_finite())
        {
            self.finite.set(false);
        }
        reading
    }

    /// `out` when every reading so far was finite.
    fn finite<T>(&self, out: T) -> Option<T> {
        self.finite.get().then_some(out)
    }
}

impl<'s> Path<'s> {
    pub(super) fn modal(h_ps: u64, modes: &'s Modes, start: Point<'_>, rate: &[f64]) -> Path<'s> {
        let y0 = modes.to_modes(start.state);
        let y1 = modes.to_modes(start.slope);
        let rate = modes.to_modes(rate).to_vec();
        let y2 = (0..y0.len())
            .map(|m| -modes.lambda[m] * y1[m] + rate[m])
            .collect();
        Path {
            h_ps,
            h: h_ps as f64 / 1e12,
            form: Inner::Modes {
                modes,
                y0: y0.to_vec(),
                y1: y1.to_vec(),
                y2,
                rate,
            },
        }
    }

    pub(super) fn block(
        h_ps: u64,
        (a, ladder): (&'s [f64], &'s Ladder),
        start: Point<'_>,
        rate: Vec<f64>,
    ) -> Path<'s> {
        Path {
            h_ps,
            h: h_ps as f64 / 1e12,
            form: Inner::Block {
                a,
                ladder,
                x0: start.state.to_vec(),
                s0: start.slope.to_vec(),
                rate,
                samples: OnceCell::new(),
            },
        }
    }

    /// Whether the path's coefficients, its curvature and third derivative at the start, and its
    /// state and slope at the end are finite, which its step checks before it gives it out.
    pub(super) fn holds(&self) -> bool {
        let start_finite = match &self.form {
            Inner::Modes {
                modes,
                y0,
                y1,
                y2,
                rate,
            } => {
                let third: Vec<f64> = y2.iter().zip(&modes.lambda).map(|(y, l)| -l * y).collect();
                [y0, y1, y2, rate, &third]
                    .iter()
                    .all(|v| v.iter().all(|v| v.is_finite()))
            }
            Inner::Block {
                a, x0, s0, rate, ..
            } => {
                let k = x0.len();
                let (mut curve, mut third) = (vec![0.0; k], vec![0.0; k]);
                dense::apply(k, a, s0, &mut curve);
                for (c, r) in curve.iter_mut().zip(rate) {
                    *c += r;
                }
                dense::apply(k, a, &curve, &mut third);
                curve.iter().chain(&third).all(|v| v.is_finite())
            }
        };
        start_finite && self.at(self.h_ps).is_some()
    }

    fn k(&self) -> usize {
        match &self.form {
            Inner::Modes { y0, .. } => y0.len(),
            Inner::Block { x0, .. } => x0.len(),
        }
    }

    /// Whether `column` has one finite weight on each store's state and slope.
    fn fits(&self, column: &Column) -> bool {
        let k = self.k();
        column.state.len() == k
            && column.slope.len() == k
            && column
                .state
                .iter()
                .chain(&column.slope)
                .all(|w| w.is_finite())
    }

    /// The island's states and slopes `at_ps` into the step. `None` when one is not finite.
    pub(crate) fn at(&self, at_ps: u64) -> Option<(Vec<f64>, Vec<f64>)> {
        let (state, slope) = self.at_unchecked(at_ps);
        let finite = state.iter().chain(&slope).all(|v| v.is_finite());
        finite.then_some((state, slope))
    }

    fn at_unchecked(&self, at_ps: u64) -> (Vec<f64>, Vec<f64>) {
        let t = seconds(at_ps.min(self.h_ps));
        match &self.form {
            Inner::Modes {
                modes,
                y0,
                y1,
                rate,
                ..
            } => {
                let k = y0.len();
                let (mut y, mut dy) = (vec![0.0; k], vec![0.0; k]);
                for m in 0..k {
                    let (e, ramp, bend) = shape(modes.lambda[m], t);
                    y[m] = y0[m] + ramp * y1[m] + bend * rate[m];
                    dy[m] = e * y1[m] + ramp * rate[m];
                }
                (modes.to_stores(&y).to_vec(), modes.to_stores(&dy).to_vec())
            }
            Inner::Block {
                a,
                ladder,
                x0,
                s0,
                rate,
                ..
            } => ladder.state_at(a, (x0, s0), rate, t),
        }
    }

    /// How far each store leaves the line between its values at `from_ps` and `to_ps` into the
    /// step, over `limit` for that store, at most, and a time strictly between the two where
    /// the store furthest over its limit leaves it most. A mode's slope only rises or only falls,
    /// so its own departure from its line has one turn, where its slope is the line's, and that
    /// has a closed form. A store's departure is bounded by the sum of its modes'. `None` in the
    /// block form, between two picoseconds side by side, or where a value is not finite.
    pub(crate) fn bend(&self, (from_ps, to_ps): (u64, u64), limit: &[f64]) -> Option<(f64, u64)> {
        let Inner::Modes {
            modes,
            y0,
            y1,
            y2,
            rate,
        } = &self.form
        else {
            return None;
        };
        if to_ps <= from_ps.saturating_add(1) || to_ps > self.h_ps {
            return None;
        }
        let k = y0.len();
        let (a, b) = (seconds(from_ps), seconds(to_ps));
        let span = b - a;
        let mut away: Lanes = Lanes::filled(k);
        let mut at: Lanes = Lanes::filled(k);
        for m in 0..k {
            let lambda = modes.lambda[m];
            let value = |t: f64| {
                let (_, ramp, bend) = shape(lambda, t);
                y0[m] + ramp * y1[m] + bend * rate[m]
            };
            let (from, to) = (value(a), value(b));
            let line = (to - from) / span;
            let (e, ramp, _) = shape(lambda, a);
            // `y'(a + s) = y'(a) + y''(a) s phi1(-l s)`, which is the line's slope at one `s`.
            let curve = y2[m] * e;
            let need = line - (e * y1[m] + ramp * rate[m]);
            let s = match (curve == 0.0, lambda == 0.0) {
                (true, _) => 0.5 * span,
                (false, true) => need / curve,
                (false, false) => -libm::log1p(-lambda * need / curve) / lambda,
            };
            let s = match s.is_finite() && s > 0.0 && s < span {
                true => s,
                false => 0.5 * span,
            };
            away[m] = (value(a + s) - from - line * s).abs();
            at[m] = a + s;
        }
        let mut worst = (0.0f64, None);
        for (i, &limit) in limit.iter().enumerate().take(k) {
            let shares = (0..k).map(|m| modes.out[i * k + m].abs() * away[m]);
            let total: f64 = shares.clone().sum();
            let ratio = total / limit;
            if !ratio.is_finite() {
                return None;
            }
            if ratio > worst.0 {
                let largest =
                    shares
                        .enumerate()
                        .fold((0, -1.0), |best, (m, share)| match share > best.1 {
                            true => (m, share),
                            false => best,
                        });
                worst = (ratio, Some(at[largest.0]));
            }
        }
        let split = worst.1.map_or(from_ps + (to_ps - from_ps) / 2, |t| {
            (libm::round(t * 1e12) as u64).clamp(from_ps + 1, to_ps - 1)
        });
        Some((worst.0, split))
    }

    /// How far each store's state integrates past the trapezoid through its values at `at_ps`,
    /// ascending picoseconds from 0 to the step's end, in volt seconds. Each mode has the closed
    /// form of [`modes::trapezoid_misses`] on each piece. `None` in the block form, for times
    /// that do not ascend inside the step, or where a value is not finite.
    pub(crate) fn departures(&self, at_ps: &[u64]) -> Option<Lanes> {
        let Inner::Modes {
            modes,
            y0,
            y1,
            rate,
            ..
        } = &self.form
        else {
            return None;
        };
        let k = y0.len();
        let ordered = at_ps.windows(2).all(|pair| pair[0] < pair[1]);
        if !ordered || at_ps.last().is_some_and(|&last| last > self.h_ps) {
            return None;
        }
        let mut miss = Lanes::filled(k);
        for pair in at_ps.windows(2) {
            let (a, span) = (seconds(pair[0]), seconds(pair[1] - pair[0]));
            for m in 0..k {
                let lambda = modes.lambda[m];
                let (e, ramp, _) = shape(lambda, a);
                let slope = e * y1[m] + ramp * rate[m];
                let (on_slope, on_rate) = modes::trapezoid_misses(-lambda * span);
                miss[m] += span * span * (on_slope * slope + span * on_rate * rate[m]);
            }
        }
        let out = modes.to_stores(&miss);
        out.iter().all(|v| v.is_finite()).then_some(out)
    }

    /// Every extreme of `column` strictly inside the step, earliest first.
    pub(crate) fn extremes(&self, column: &Column) -> Option<Vec<Extreme>> {
        let read = self.reader(column)?;
        let extremes = self.interior(column, &read);
        read.finite(extremes)
    }

    fn interior(&self, column: &Column, read: &Reader<'_>) -> Vec<Extreme> {
        self.turns(column, read)
            .into_iter()
            .filter(|turn| turn.at_ps > 0 && turn.at_ps < self.h_ps)
            .collect()
    }

    /// The column's highest value over the whole step, ends included, or its lowest when `high`
    /// is false. The earliest of a tie.
    pub(crate) fn peak(&self, column: &Column, high: bool) -> Option<Extreme> {
        let read = self.reader(column)?;
        let mut best = Extreme {
            at_ps: 0,
            value: read.at(0.0).0,
            high,
        };
        let candidates = self
            .interior(column, &read)
            .into_iter()
            .filter(|turn| turn.high == high)
            .chain([Extreme {
                at_ps: self.h_ps,
                value: read.at(self.h).0,
                high,
            }]);
        for candidate in candidates {
            let better = match high {
                true => candidate.value > best.value,
                false => candidate.value < best.value,
            };
            if better {
                best = candidate;
            }
        }
        read.finite(best)
    }

    /// The first picosecond in `(0, h]` where `column` goes above `level`, from at or below it the
    /// picosecond before, when `rising`, or goes to or below it from above when not: `Some(None)`
    /// when it does not, and `None` for a level that is not finite.
    pub(crate) fn crossing(
        &self,
        column: &Column,
        level: f64,
        rising: bool,
    ) -> Option<Option<u64>> {
        if !level.is_finite() {
            return None;
        }
        let read = self.reader(column)?;
        let above = |ps: u64| read.at(seconds(ps)).0 > level;
        let mut bounds = vec![0];
        bounds.extend(self.turns(column, &read).into_iter().map(|turn| turn.at_ps));
        bounds.push(self.h_ps);
        bounds.dedup();
        let mut crossed = None;
        for pair in bounds.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            if above(from) == rising || above(to) != rising {
                continue;
            }
            let t = root(seconds(from), seconds(to), |t| {
                let (value, rate, _) = read.at(t);
                (value - level, rate)
            });
            crossed = Some(first(from, to, t, |ps| above(ps) == rising));
            break;
        }
        read.finite(crossed)
    }

    /// Every turn of `column` on the whole picoseconds of `[0, h]`, earliest first: where its
    /// rate changes sign, the picosecond on either side that is higher for a peak, or lower
    /// for a trough.
    fn turns(&self, column: &Column, read: &Reader<'_>) -> Vec<Extreme> {
        let bounds = self.bends(column);
        let rises: Vec<bool> = bounds.iter().map(|&t| read.at(t).1 > 0.0).collect();
        let mut turns: Vec<Extreme> = Vec::new();
        for (pair, rise) in bounds.windows(2).zip(rises.windows(2)) {
            let (u, v) = (pair[0], pair[1]);
            let rising = rise[0];
            if rising == rise[1] {
                continue;
            }
            let t = root(u, v, |t| {
                let (_, rate, curve) = read.at(t);
                (rate, curve)
            });
            let ps = (t * 1e12).clamp(0.0, self.h_ps as f64);
            let candidates = [libm::floor(ps) as u64, libm::ceil(ps) as u64];
            let values = candidates.map(|ps| read.at(seconds(ps)).0);
            let second = match rising {
                true => values[1] > values[0],
                false => values[1] < values[0],
            };
            let (at_ps, value) = if second {
                (candidates[1], values[1])
            } else {
                (candidates[0], values[0])
            };
            if turns.last().is_none_or(|last| last.at_ps < at_ps) {
                turns.push(Extreme {
                    at_ps,
                    value,
                    high: rising,
                });
            }
        }
        turns
    }

    /// Times from 0 to `h`, ascending, between which the column's rate changes sign at most once.
    fn bends(&self, column: &Column) -> Vec<f64> {
        let mut bounds = vec![0.0];
        match &self.form {
            Inner::Modes { modes, y2, .. } => {
                let (u, w) = project(modes, column);
                // c'' = sum (u - l w) y2 e^(-l t).
                let terms: Vec<(f64, f64)> = (0..y2.len())
                    .map(|m| {
                        let lambda = modes.lambda[m];
                        (lambda, (u[m] - lambda * w[m]) * y2[m])
                    })
                    .collect();
                bounds.extend(sign_changes(&terms, 0.0, self.h));
            }
            Inner::Block { .. } => bounds.extend(self.samples().iter().map(|sample| sample.t)),
        }
        bounds.push(self.h);
        bounds.dedup();
        bounds
    }

    /// The block form's samples inside the step, ascending.
    fn samples(&self) -> &[Sample] {
        let Inner::Block {
            a,
            ladder,
            x0,
            s0,
            rate,
            samples,
        } = &self.form
        else {
            return &[];
        };
        samples.get_or_init(|| {
            let k = x0.len();
            let cells = 1u32 << SAMPLED;
            let cell = ladder.squarings - SAMPLED;
            let derivatives = |x: Vec<f64>, slope: Vec<f64>| -> [Vec<f64>; 4] {
                let mut curve = vec![0.0; k];
                dense::apply(k, a, &slope, &mut curve);
                for (c, r) in curve.iter_mut().zip(rate.iter()) {
                    *c += r;
                }
                let mut third = vec![0.0; k];
                dense::apply(k, a, &curve, &mut third);
                [x, slope, curve, third]
            };
            let mut out = Vec::new();
            // Halvings of the first cell, where a stiff mode does its work.
            for j in 0..cell {
                let (mut x, mut s) = (x0.clone(), s0.clone());
                ladder.advance(j, rate, &mut x, &mut s);
                out.push(Sample {
                    t: ladder.delta0 * (1u128 << j) as f64,
                    derivatives: derivatives(x, s),
                });
            }
            let width = ladder.delta0 * (1u128 << cell) as f64;
            let (mut x, mut s) = (x0.clone(), s0.clone());
            for i in 1..cells {
                ladder.advance(cell, rate, &mut x, &mut s);
                out.push(Sample {
                    t: width * i as f64,
                    derivatives: derivatives(x.clone(), s.clone()),
                });
            }
            out
        })
    }

    /// Reads `column` at a time in seconds. `None` for a column that does not fit the island.
    fn reader<'c>(&'c self, column: &'c Column) -> Option<Reader<'c>> {
        if !self.fits(column) {
            return None;
        }
        let read: Box<dyn Fn(f64) -> Reading + 'c> = match &self.form {
            Inner::Modes {
                modes,
                y0,
                y1,
                y2,
                rate,
            } => {
                let (u, w) = project(modes, column);
                Box::new(move |t| {
                    let (mut value, mut slope, mut curve) = (0.0, 0.0, 0.0);
                    for m in 0..y0.len() {
                        let lambda = modes.lambda[m];
                        let (e, ramp, bend) = shape(lambda, t);
                        let y = y0[m] + ramp * y1[m] + bend * rate[m];
                        let dy = e * y1[m] + ramp * rate[m];
                        let ddy = e * y2[m];
                        let dddy = -lambda * ddy;
                        value += u[m] * y + w[m] * dy;
                        slope += u[m] * dy + w[m] * ddy;
                        curve += u[m] * ddy + w[m] * dddy;
                    }
                    (value, slope, curve)
                })
            }
            Inner::Block { a, x0, rate, .. } => Box::new(move |t| {
                let (x, slope) = self.at_time(t);
                let k = x0.len();
                let mut curve = vec![0.0; k];
                dense::apply(k, a, &slope, &mut curve);
                for (c, r) in curve.iter_mut().zip(rate.iter()) {
                    *c += r;
                }
                let mut third = vec![0.0; k];
                dense::apply(k, a, &curve, &mut third);
                (
                    dense::dot(&column.state, &x) + dense::dot(&column.slope, &slope),
                    dense::dot(&column.state, &slope) + dense::dot(&column.slope, &curve),
                    dense::dot(&column.state, &curve) + dense::dot(&column.slope, &third),
                )
            }),
        };
        Some(Reader {
            read,
            finite: Cell::new(true),
        })
    }

    /// The block form's state and slope at `t` seconds, from a sample when `t` is one.
    fn at_time(&self, t: f64) -> (Vec<f64>, Vec<f64>) {
        let Inner::Block {
            a,
            ladder,
            x0,
            s0,
            rate,
            ..
        } = &self.form
        else {
            unreachable!("only the block form reads its ladder");
        };
        if let Some(samples) = self.form_samples()
            && let Ok(i) = samples.binary_search_by(|sample| sample.t.total_cmp(&t))
        {
            let [x, slope, ..] = &samples[i].derivatives;
            return (x.clone(), slope.clone());
        }
        ladder.state_at(a, (x0, s0), rate, t)
    }

    fn form_samples(&self) -> Option<&[Sample]> {
        match &self.form {
            Inner::Block { samples, .. } => samples.get().map(Vec::as_slice),
            Inner::Modes { .. } => None,
        }
    }
}

/// A column's weights on the modes' coordinates: `out^T state` and `out^T slope`.
fn project(modes: &Modes, column: &Column) -> (Vec<f64>, Vec<f64>) {
    let k = column.state.len();
    let mut u = vec![0.0; k];
    let mut w = vec![0.0; k];
    dense::apply_transposed(k, &modes.out, &column.state, &mut u);
    dense::apply_transposed(k, &modes.out, &column.slope, &mut w);
    (u, w)
}

/// `e^(-l t)`, `t phi1(-l t)` and `t^2 phi2(-l t)`: a mode's share of its start, its slope at
/// the start, and its drive's rate, `t` into the step.
fn shape(lambda: f64, t: f64) -> (f64, f64, f64) {
    if t == 0.0 {
        return (1.0, 0.0, 0.0);
    }
    let phis = modes::phis(-lambda * t);
    (phis.e, t * phis.phi1, t * t * phis.phi2)
}

/// Each time in `(lo, hi)` where `sum a e^(-l t)` changes sign, ascending, for `terms` of
/// `(l, a)` with `l` ascending. Times `e^(l_0 t)`, the sum is monotone between the sign changes of
/// its derivative, which is `e^(l_0 t)` times the shorter sum of `(l_0 - l) a e^(-l t)`.
fn sign_changes(terms: &[(f64, f64)], lo: f64, hi: f64) -> Vec<f64> {
    let terms: Vec<(f64, f64)> = terms.iter().copied().filter(|&(_, a)| a != 0.0).collect();
    if terms.len() < 2 {
        return Vec::new();
    }
    if let [(l0, a0), (l1, a1)] = terms[..] {
        // `a0 + a1 e^(-(l1 - l0) t)` has its one root in closed form, when the signs allow it.
        let (from, to) = (
            a0 + a1 * libm::exp(-(l1 - l0) * lo),
            a0 + a1 * libm::exp(-(l1 - l0) * hi),
        );
        if (from > 0.0) == (to > 0.0) {
            return Vec::new();
        }
        let t = libm::log(-a1 / a0) / (l1 - l0);
        return vec![t.clamp(lo, hi)];
    }
    let first = terms[0].0;
    let lower: Vec<(f64, f64)> = terms[1..]
        .iter()
        .map(|&(lambda, a)| (lambda, (first - lambda) * a))
        .collect();
    let mut bounds = vec![lo];
    bounds.extend(sign_changes(&lower, lo, hi));
    bounds.push(hi);
    // The sum times e^(l_0 t), so its slowest term does not underflow.
    let scaled = |t: f64| -> (f64, f64) {
        let (mut value, mut slope) = (0.0, 0.0);
        for &(lambda, a) in &terms {
            let rate = lambda - first;
            let term = match t == 0.0 {
                true => a,
                false => a * libm::exp(-rate * t),
            };
            value += term;
            slope -= rate * term;
        }
        (value, slope)
    };
    let mut out = Vec::new();
    for pair in bounds.windows(2) {
        let (u, v) = (pair[0], pair[1]);
        if (scaled(u).0 > 0.0) != (scaled(v).0 > 0.0) {
            out.push(root(u, v, scaled));
        }
    }
    out
}

/// A root of `f` between `lo` and `hi`, where `f` changes sign, with `f` giving its value and
/// slope: Newton's steps, and a bisection whenever a step would leave the bracket or not halve
/// it, after Numerical Recipes' `rtsafe`.
fn root(lo: f64, hi: f64, f: impl Fn(f64) -> (f64, f64)) -> f64 {
    let (mut low, mut high) = match f(lo).0 > 0.0 {
        true => (hi, lo),
        false => (lo, hi),
    };
    let mut x = 0.5 * (lo + hi);
    let mut step = (hi - lo).abs();
    let mut last = step;
    let (mut value, mut slope) = f(x);
    for _ in 0..MOST_ITERATIONS {
        if value == 0.0 {
            break;
        }
        let leaves = ((x - high) * slope - value) * ((x - low) * slope - value) > 0.0;
        let slow = (2.0 * value).abs() > (last * slope).abs();
        last = step;
        if leaves || slow || !slope.is_finite() || slope == 0.0 {
            step = 0.5 * (high - low);
            x = low + step;
        } else {
            step = value / slope;
            x -= step;
        }
        if step.abs() < RESOLUTION {
            break;
        }
        (value, slope) = f(x);
        if value > 0.0 {
            high = x;
        } else {
            low = x;
        }
    }
    x
}

/// The first whole picosecond in `(from, to]` where `test` holds, for a `test` that holds from
/// some picosecond on and not before it. The picosecond after `t` seconds is tried first, and a
/// bisection settles it when that is not the one.
fn first(from: u64, to: u64, t: f64, test: impl Fn(u64) -> bool) -> u64 {
    let guess = (libm::ceil(t * 1e12) as u64).clamp(from + 1, to);
    if test(guess) && (guess == from + 1 || !test(guess - 1)) {
        return guess;
    }
    let (mut lo, mut hi) = (from, to);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if test(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

fn seconds(ps: u64) -> f64 {
    ps as f64 / 1e12
}
