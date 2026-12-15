//! The rail island: a few capacitor stores that take one coupled exact step together.
//!
//! Between two landings the island's stores obey `C x' = -Y (x - x_inf(t))`. `x` is their
//! voltages, `C` their capacitances, `Y` the admittance the rest of the circuit shows them, and
//! `x_inf` the voltages the rest would hold them at. With `A = -C^-1 Y` and the drive
//! `b = x' - A x`, which is `C^-1 Y x_inf`, a step of `h` from `x0` is
//!
//! `x1 = E x0 + h (phi1 - phi2) b0 + h phi2 b1`,
//!
//! with `E = e^(A h)`, `phi1 = (E - I) (A h)^-1` and `phi2 = (phi1 - I) (A h)^-1`. It is exact
//! while the drive moves on a line over the step, however long the step is against the
//! island's time constants. Putting `b1 = x1' - A x1` into it gives the step's companion, the
//! island's currents at the step's end from its states there:
//!
//! `C x1' = G x1 + s`, with `G = C (h phi2)^-1 phi1` and
//! `s = -C (h phi2)^-1 (E x0 + h (phi1 - phi2) b0)`.
//!
//! Since `E - h (phi1 - phi2) A = phi1`, the source is also `s = -(G x0 + M x0')`, with
//! `M = C (h phi2)^-1 h (phi1 - phi2)`, so the step's currents are `G (x1 - x0) - M x0'`. The
//! module computes it that way, and reads every drive as a change, `(x1' - x0') - A (x1 - x0)`.
//! It takes `G x0` through the same `G` the step stamps, so a state the step holds still
//! reads a current of the solve's rounding of `G (x1 - x0)`, not of `G x0`'s: through the
//! modes, a 200 uF rail held at 48 V over 37 ps read 60 nA where it moved 1e-13 A.
//! On a held rail the drive itself is the large `C^-1 Y x_inf`, millions of volts a second, and
//! its rounding would land in currents of milliamperes.
//!
//! The step loop stamps the companion on the island's branch rows in place of BDF2's, so every
//! landing is still one Newton solve of the whole circuit. As `h` goes to 0 it is the
//! trapezoid's, `2 C (x1 - x0) / h - C x0'`.
//!
//! The error of a step is the drive's departure from its chord over the step. Where the drive
//! is `b(s) = L(s) + s (s - h) q(s)` with `L` the chord, the step lands
//! `int_0^h e^(A (h - s)) s (h - s) q(s) ds` from the closed form, and on each mode that is
//! `W2 q(eta)` for some `eta` inside the step, with `W2 = h^3 (phi2 - 2 phi3)`, since the
//! kernel has one sign. So the error reads the drive's curvature inside the step. Three drive
//! values see it only as the quadratic through them, whose curvature is the drive's at their
//! mean time, before the step's middle, and a third derivative moves the two apart. On a cubic
//! drive whose curvature crosses zero near that mean the quadratic sees nothing while the step
//! is off. That takes a fourth value.
//!
//! With the two accepted points before the start, the step's error is read under four fits of
//! the drive: the quadratic through the last three values, the cubic through all four, and that
//! cubic's `q` held at its value at the step's start or end. The cubic's error,
//! `W2 q(0) + W3 q'` with `W3 = h^4 (2 phi3 - 6 phi4)`, is exact on every cubic drive. Its `q` is
//! a line, so on each mode the two held values bracket the error too, and keep a margin where
//! the drive is not quite a cubic. The quadratic, whose points are nearer the step, bounds a
//! drive that decays faster than the cubic's longer reach can fit. A fifth fit, below, bounds a
//! curvature that sets in at the step's start. On each mode the error is taken to lie between
//! the least and the greatest of the five, and on each store it is the sum over the modes
//! largest in magnitude that those ranges allow, each mode taken on its own. A store's error can
//! cancel across the modes where the fits' errors do not cancel alike, and the largest of the
//! fits' own sums then falls far under it. The block form has no modes, so it takes the largest
//! of the five on each store. A segment's first two steps have fewer
//! points, and no estimate from two or three values bounds every cubic. The first is held to
//! `h (phi1 - phi2) (b1 - b0)`, the error of the same step with the drive held at its end,
//! `h^2 b' / 2` as `h` goes to 0, as backward Euler's first step is. The second takes the range
//! of that and the quadratic's. Every drive is read with the step's own `A`, so a refit `Y`
//! changes the history's drives with it.
//!
//! The fifth fit holds the error of a curvature that sets in at the step's start, as where a part
//! leaves its linear range or a chip's edge switches on a draw that bends, and that the points
//! before cannot show. Fitted through them, the polynomials spread its change over their whole
//! reach, and on a step of `h` after one of `h1` read about `h / (h + h1)` of it. A short step
//! after a long one, as at an edge, then lands outside the bound: an SSD1306 module's regulator
//! turning on read 6.5 tolerances off a fine reference, and a MAX7219 entering its draw's ramp
//! 10.6. So the drive's change over the step less what the quadratic through the three values
//! before it foretells is taken as moving at the step's start, `h (phi1 - phi2)` times it,
//! which bounds such a change wherever it sets in on a mode slower than the step. On a smooth
//! drive it reads the cubic's third derivative and can stand twice over the truth.
//!
//! A step's functions of `A h` come in one of two forms. When `Y` is symmetric bit for bit, as
//! a reciprocal neighbourhood makes it, [`modes`] splits the island into its modes and each
//! function is a scalar of each mode, from the `libm` crate. Otherwise [`block`] takes them
//! from one exponential of a 3k by 3k block matrix, with plus, minus, times and divide only.
//! Either way each target gives the same bits.
//!
//! Inside a step each column of the island, a store's voltage or current, is a sum of the
//! island's modes and a line. [`Path`] reads it at any picosecond, and locates its extremes
//! inside the step and the picosecond it crosses a level, so ratings and the envelope see what
//! happened between two landings that may be milliseconds apart.

// Only the step loop with `rail-island` on and the tests call it.
#![cfg_attr(not(test), allow(dead_code))]

mod block;
pub(crate) mod dense;
pub(crate) mod lanes;
mod modes;
pub(crate) mod path;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use path::Path;

use block::Block;
pub(crate) use lanes::{Lanes, MOST};
use modes::{Modes, Scalars};

/// `1 / j!`, for the block form's Taylor polynomials and the modal form's series.
const INVERSE_FACTORIAL: [f64; 24] = {
    let mut out = [1.0; 24];
    let mut j = 1;
    while j < out.len() {
        out[j] = out[j - 1] / j as f64;
        j += 1;
    }
    out
};

/// Which form a step's functions of `A h` take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    /// `Y` is symmetric, so the island splits into real modes.
    Modes,
    /// Any `Y`, by the block exponential.
    Block,
}

/// The island's stores at one accepted point: each store's state, a capacitor's voltage, and
/// its slope, the capacitor's current over its capacitance.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Point<'a> {
    pub(crate) state: &'a [f64],
    pub(crate) slope: &'a [f64],
}

/// An accepted point before a step's start, and the step in ps from it to the next accepted
/// point.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Before<'a> {
    pub(crate) point: Point<'a>,
    pub(crate) h_ps: u64,
}

/// The accepted points before a step's start that its error reads, the latest first.
#[derive(Clone, Copy, Debug)]
pub(crate) enum History<'a> {
    /// A segment's first step.
    Start,
    /// A segment's second step.
    One(Before<'a>),
    /// Any later step.
    Two(Before<'a>, Before<'a>),
}

/// The island's currents at a step's end from its states there: `conductance x + source`.
/// `conductance` is k by k and row-major.
#[derive(Clone, Debug)]
pub(crate) struct Companion<'s> {
    pub(crate) conductance: &'s [f64],
    pub(crate) source: Lanes,
}

/// A step's local truncation error on each store, in the state's units, and the order its error
/// grows with: 1 on a segment's first two steps and 2 after them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Error {
    pub(crate) by_store: Lanes,
    pub(crate) order: u32,
}

/// An island's capacitances, and the last fit and step it took. Both are caches: a step from
/// the same bits of `Y` and `h` gives the same bits fitted afresh, so the cache need not be
/// copied on a landing or a rewind.
#[derive(Clone, Debug)]
pub(crate) struct Island {
    farad: Vec<f64>,
    /// Tests set it to hold the block form to the modal one on a symmetric `Y`.
    block_only: bool,
    fit: Option<Fit>,
    stepped: Option<Stepped>,
}

/// The island's linear model for one `Y`.
#[derive(Clone, Debug)]
struct Fit {
    y_bits: Vec<u64>,
    /// `A = -C^-1 Y`.
    a: Vec<f64>,
    /// `Some` when `Y` is symmetric and its modes settled.
    modes: Option<Arc<Modes>>,
}

/// One step of `h` on the fit.
#[derive(Clone, Debug)]
struct Stepped {
    h_ps: u64,
    h: f64,
    conductance: Vec<f64>,
    kind: Kind,
}

#[derive(Clone, Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "an island holds one, and its scalars in place cost no allocation per step size"
)]
enum Kind {
    Modes { modes: Arc<Modes>, scalars: Scalars },
    Block(Block),
}

impl Island {
    /// An island of stores with these capacitances. `None` unless there are at least one and at
    /// most [`MOST`], and each is finite and above 0.
    pub(crate) fn new(farad: Vec<f64>) -> Option<Island> {
        let held = !farad.is_empty()
            && farad.len() <= MOST
            && farad.iter().all(|&c| c > 0.0 && c.is_finite());
        held.then_some(Island {
            farad,
            block_only: false,
            fit: None,
            stepped: None,
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.farad.len()
    }

    pub(crate) fn farad(&self) -> &[f64] {
        &self.farad
    }

    /// A step of `h_ps` with the island's admittance `y`, k by k and row-major. The fit is
    /// reused while the bits of `y` repeat, and the step while `h_ps` repeats too. `None` for a
    /// step of 0 ps, a `y` that is not k by k or not finite, and a step that cannot be taken in
    /// `f64`, as a mode that grows past it.
    pub(crate) fn step(&mut self, y: &[f64], h_ps: u64) -> Option<Step<'_>> {
        let k = self.len();
        if h_ps == 0 || y.len() != k * k || !y.iter().all(|y| y.is_finite()) {
            return None;
        }
        let same_fit = self.fit.as_ref().is_some_and(|fit| {
            fit.y_bits.len() == y.len()
                && fit
                    .y_bits
                    .iter()
                    .zip(y)
                    .all(|(&bits, y)| bits == y.to_bits())
        });
        if !same_fit {
            self.stepped = None;
            self.fit = Some(self.fit_to(y));
        }
        let fit = self.fit.as_ref()?;
        if self
            .stepped
            .as_ref()
            .is_none_or(|stepped| stepped.h_ps != h_ps)
        {
            self.stepped = None;
            let h = h_ps as f64 / 1e12;
            let (kind, conductance) = match &fit.modes {
                Some(modes) => {
                    let (scalars, conductance) = modes.step(h)?;
                    let modes = modes.clone();
                    (Kind::Modes { modes, scalars }, conductance)
                }
                None => {
                    let (block, conductance) = Block::new(k, &fit.a, &self.farad, h)?;
                    (Kind::Block(block), conductance)
                }
            };
            self.stepped = Some(Stepped {
                h_ps,
                h,
                conductance,
                kind,
            });
        }
        Some(Step {
            farad: &self.farad,
            fit,
            stepped: self.stepped.as_ref()?,
        })
    }

    fn fit_to(&self, y: &[f64]) -> Fit {
        let k = self.len();
        let a = (0..k * k)
            .map(|idx| -y[idx] / self.farad[idx / k])
            .collect();
        let symmetric =
            (0..k).all(|i| (0..i).all(|j| y[i * k + j].to_bits() == y[j * k + i].to_bits()));
        Fit {
            y_bits: y.iter().map(|y| y.to_bits()).collect(),
            a,
            modes: (symmetric && !self.block_only)
                .then(|| Modes::new(&self.farad, y))
                .flatten()
                .map(Arc::new),
        }
    }
}

/// One step of an island, fitted and ready.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Step<'s> {
    farad: &'s [f64],
    fit: &'s Fit,
    stepped: &'s Stepped,
}

impl<'s> Step<'s> {
    pub(crate) fn form(&self) -> Form {
        match self.stepped.kind {
            Kind::Modes { .. } => Form::Modes,
            Kind::Block(_) => Form::Block,
        }
    }

    fn k(&self) -> usize {
        self.farad.len()
    }

    /// Whether `point` has a finite state and slope for each store.
    fn holds(&self, point: Point<'_>) -> bool {
        let k = self.k();
        point.state.len() == k
            && point.slope.len() == k
            && point.state.iter().chain(point.slope).all(|v| v.is_finite())
    }

    /// How the drive moved from `from` to `to`: `(to' - from') - A (to - from)`.
    fn drive_change(&self, from: Point<'_>, to: Point<'_>) -> Lanes {
        let k = self.k();
        let moved: Lanes = to
            .state
            .iter()
            .zip(from.state)
            .map(|(t, f)| t - f)
            .collect();
        let mut out = Lanes::filled(k);
        dense::apply(k, &self.fit.a, &moved, &mut out);
        for (out, (t, f)) in out.iter_mut().zip(to.slope.iter().zip(from.slope)) {
            *out = (t - f) - *out;
        }
        out
    }

    /// The step's companion from its start. `None` for a start that is not finite, or a source
    /// that is not.
    pub(crate) fn companion(&self, start: Point<'_>) -> Option<Companion<'s>> {
        if !self.holds(start) {
            return None;
        }
        let k = self.k();
        let source: Lanes = match &self.stepped.kind {
            Kind::Modes { modes, scalars } => {
                let mut held = Lanes::filled(k);
                dense::apply(k, &self.stepped.conductance, start.state, &mut held);
                let s0 = modes.to_modes(start.slope);
                let r: Lanes = (0..k).map(|m| scalars.q[m] * s0[m]).collect();
                let moving = modes.to_charges(&r);
                held.iter().zip(&moving).map(|(h, m)| -(h + m)).collect()
            }
            Kind::Block(block) => {
                let (mut held, mut moving) = (Lanes::filled(k), Lanes::filled(k));
                dense::apply(k, &self.stepped.conductance, start.state, &mut held);
                dense::apply(k, &block.m, start.slope, &mut moving);
                held.iter().zip(&moving).map(|(h, m)| -(h + m)).collect()
            }
        };
        source.iter().all(|s| s.is_finite()).then_some(Companion {
            conductance: &self.stepped.conductance,
            source,
        })
    }

    /// The step's local truncation error, from its start, the accepted points before it in its
    /// segment, and its end. `None` for a point that is not finite, a step of 0 ps between two
    /// of them, or a fit or an error that is not finite, as where the drive's change overflows.
    pub(crate) fn error(
        &self,
        start: Point<'_>,
        history: History<'_>,
        end: Point<'_>,
    ) -> Option<Error> {
        let fair = |b: &Before<'_>| b.h_ps > 0 && self.holds(b.point);
        let history_holds = match &history {
            History::Start => true,
            History::One(last) => fair(last),
            History::Two(last, older) => fair(last) && fair(older),
        };
        if !self.holds(start) || !self.holds(end) || !history_holds {
            return None;
        }
        // The drive's change over each step, with the step's length, the latest first.
        let change = (self.drive_change(start, end), self.stepped.h);
        let (by_store, order) = match history {
            History::Start => (self.bound(&[&self.held(&change.0)])?, 1),
            History::One(last) => {
                let earlier = (self.drive_change(last.point, start), seconds(last.h_ps));
                let bent = self.bent(&curvature(&change, &earlier), false).0;
                (self.bound(&[&self.held(&change.0), &bent])?, 1)
            }
            History::Two(last, older) => {
                let earlier = (self.drive_change(last.point, start), seconds(last.h_ps));
                let earliest = (
                    self.drive_change(older.point, last.point),
                    seconds(older.h_ps),
                );
                let (h, h1) = (change.1, earlier.1);
                let curve = curvature(&change, &earlier);
                let curve_before = curvature(&earlier, &earliest);
                let reach = h + h1 + earliest.1;
                let turn: Lanes = curve
                    .iter()
                    .zip(&curve_before)
                    .map(|(c, b)| (c - b) / reach)
                    .collect();
                // On the cubic through the four values, `q(s) = curve + turn (s + h1)`.
                let bent = self.bent(&curve, false).0;
                let (bent_turn, twisted) = self.bent(&turn, true);
                let held_at = |s: f64| -> Lanes {
                    bent.iter()
                        .zip(&bent_turn)
                        .map(|(b, t)| b + (s + h1) * t)
                        .collect()
                };
                let (at_start, at_end) = (held_at(0.0), held_at(h));
                let cubic: Lanes = at_start
                    .iter()
                    .zip(twisted.iter().flatten())
                    .map(|(s, t)| s + t)
                    .collect();
                // The drive's change over the step less what the quadratic through the three
                // values before it foretells.
                let unforeseen: Lanes = curve
                    .iter()
                    .zip(&curve_before)
                    .map(|(c, b)| (c - b) * h * (h + h1))
                    .collect();
                let unforeseen = self.held(&unforeseen);
                (
                    self.bound(&[&bent, &cubic, &at_start, &at_end, &unforeseen])?,
                    2,
                )
            }
        };
        Some(Error { by_store, order })
    }

    /// `h (phi1 - phi2) v`: the step's error under a drive that moves by `v` at its start and
    /// then holds, in the step's basis.
    fn held(&self, v: &[f64]) -> Lanes {
        let k = self.k();
        match &self.stepped.kind {
            Kind::Modes { modes, scalars } => modes
                .to_modes(v)
                .iter()
                .zip(&scalars.d)
                .map(|(v, d)| v * d)
                .collect(),
            Kind::Block(block) => {
                let mut out = Lanes::filled(k);
                dense::apply(k, &block.d, v, &mut out);
                out
            }
        }
    }

    /// `W2 v`, the step's error under a drive that departs from its chord by `s (s - h) v`, and
    /// with `twice` also `W3 v`, its error under one that departs by `s^2 (s - h) v`, in the
    /// step's basis.
    fn bent(&self, v: &[f64], twice: bool) -> (Lanes, Option<Lanes>) {
        match &self.stepped.kind {
            Kind::Modes { modes, scalars } => {
                let v = modes.to_modes(v);
                let weigh = |weights: &[f64]| -> Lanes {
                    v.iter().zip(weights).map(|(v, w)| v * w).collect()
                };
                (weigh(&scalars.w2), twice.then(|| weigh(&scalars.w3)))
            }
            Kind::Block(block) => {
                let (bent, twisted) = block.ladder.bent(v, twice);
                (
                    bent.into_iter().collect(),
                    twisted.map(|t| t.into_iter().collect()),
                )
            }
        }
    }

    /// The error on each store from its `candidates`, each in the step's basis: the modes'
    /// coordinates in the modal form, the stores in the block form. On each coordinate, the
    /// error is taken to lie between the least and the greatest candidate. A store of the modal form is a
    /// sum over the modes, which can cancel where no candidate cancels alike, and a fit a few
    /// percent off on each mode is then far off on the sum. So it takes, of the sums the modes'
    /// ranges allow, the one largest in magnitude. `None` when a candidate is not finite.
    fn bound<V: AsRef<[f64]>>(&self, candidates: &[V]) -> Option<Lanes> {
        let mut range: Lanes<(f64, f64)> = candidates[0].as_ref().iter().map(|&v| (v, v)).collect();
        for candidate in candidates {
            for (range, &v) in range.iter_mut().zip(candidate.as_ref()) {
                if !v.is_finite() {
                    return None;
                }
                if v < range.0 {
                    range.0 = v;
                }
                if v > range.1 {
                    range.1 = v;
                }
            }
        }
        let range = match &self.stepped.kind {
            Kind::Modes { modes, .. } => modes.span(&range),
            Kind::Block(_) => range,
        };
        let by_store: Lanes = range
            .iter()
            .map(|&(lo, hi)| if lo.abs() > hi.abs() { lo } else { hi })
            .collect();
        by_store.iter().all(|e| e.is_finite()).then_some(by_store)
    }

    /// Each store's state over the step, from its start to its end, lies in its range here.
    /// Each mode's coordinate has a slope that moves monotonically over a step, so the
    /// coordinate turns at most once, and past the nearer of its ends by at most the step times
    /// the lesser of its slopes at the two ends. A store's range is the sum of the modes'.
    /// `None` in the block form, or for a point that is not finite.
    pub(crate) fn reach(&self, start: Point<'_>, end: Point<'_>) -> Option<Lanes<(f64, f64)>> {
        let Kind::Modes { modes, .. } = &self.stepped.kind else {
            return None;
        };
        if !self.holds(start) || !self.holds(end) {
            return None;
        }
        let h = self.stepped.h;
        let (y0, z0) = (modes.to_modes(start.state), modes.to_modes(start.slope));
        let (yh, zh) = (modes.to_modes(end.state), modes.to_modes(end.slope));
        let ranges: Lanes<(f64, f64)> = (0..self.k())
            .map(|m| {
                let (lo, hi) = (y0[m].min(yh[m]), y0[m].max(yh[m]));
                let past = z0[m].abs().min(zh[m].abs()) * h;
                match (z0[m] > 0.0 && zh[m] < 0.0, z0[m] < 0.0 && zh[m] > 0.0) {
                    (true, _) => (lo, hi + past),
                    (_, true) => (lo - past, hi),
                    _ => (lo, hi),
                }
            })
            .collect();
        let reach = modes.span(&ranges);
        reach
            .iter()
            .all(|(lo, hi)| lo.is_finite() && hi.is_finite())
            .then_some(reach)
    }

    /// The step's closed form from its start to its end, once its solve has landed. `None` for
    /// a point that is not finite, or a closed form whose coefficients or end are not.
    pub(crate) fn path(&self, start: Point<'_>, end: Point<'_>) -> Option<Path<'s>> {
        if !self.holds(start) || !self.holds(end) {
            return None;
        }
        let h = self.stepped.h;
        let rate: Lanes = self
            .drive_change(start, end)
            .iter()
            .map(|change| change / h)
            .collect();
        if !rate.iter().all(|r| r.is_finite()) {
            return None;
        }
        let path = match &self.stepped.kind {
            Kind::Modes { modes, .. } => Path::modal(self.stepped.h_ps, modes, start, &rate),
            Kind::Block(block) => Path::block(
                self.stepped.h_ps,
                (&self.fit.a, &block.ladder),
                start,
                rate.to_vec(),
            ),
        };
        path.holds().then_some(path)
    }
}

fn seconds(ps: u64) -> f64 {
    ps as f64 / 1e12
}

/// The drive's second divided difference over two steps, from its change and the step's length
/// on each, the later first.
fn curvature((later, h): &(Lanes, f64), (earlier, h1): &(Lanes, f64)) -> Lanes {
    later
        .iter()
        .zip(earlier)
        .map(|(l, e)| (l / h - e / h1) / (h + h1))
        .collect()
}
