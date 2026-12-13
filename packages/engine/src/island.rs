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
//! On a held rail the drive itself is the large `C^-1 Y x_inf`, millions of volts a second, and
//! its rounding would land in currents of milliamperes.
//!
//! The step loop stamps the companion on the island's branch rows in place of BDF2's, so every
//! landing is still one Newton solve of the whole circuit. As `h` goes to 0 it is the
//! trapezoid's, `2 C (x1 - x0) / h - C x0'`.
//!
//! The error of a step is the drive's departure from a line. With the accepted point before the
//! start `h1` earlier, it is `h phi2 ((b1 - b0) - (h / h1) (b0 - b_-1)) h / (3 (h + h1))`, the
//! trapezoid's second difference in the fitted basis, `h^3 b'' / 12` as `h` goes to 0. A
//! segment's first step has no point before it, so it is held to `h (phi1 - phi2) (b1 - b0)`,
//! the error of the same step with the drive held at its end, `h^2 b' / 2` as `h` goes to 0, as
//! backward Euler's first step is. Every drive is read with the step's own `A`, so a refit `Y`
//! changes the history's drives with it.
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

// The step loop does not take the island yet, so only its tests call it.
#![cfg_attr(not(test), allow(dead_code))]

mod block;
mod dense;
mod modes;
pub(crate) mod path;
#[cfg(test)]
mod tests;

use path::Path;

use block::Block;
use modes::{Modes, Scalars};

/// `1 / j!`, for the block form's Taylor polynomials and the modal form's series.
const INVERSE_FACTORIAL: [f64; 20] = {
    let mut out = [1.0; 20];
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

/// The accepted point before a step's start, and the step in ps from it to the start. With the
/// start and the step's end it is the history the trapezoid's error reads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Before<'a> {
    pub(crate) point: Point<'a>,
    pub(crate) h_ps: u64,
}

/// The island's currents at a step's end from its states there: `conductance x + source`.
/// `conductance` is k by k and row-major.
#[derive(Clone, Debug)]
pub(crate) struct Companion<'s> {
    pub(crate) conductance: &'s [f64],
    pub(crate) source: Vec<f64>,
}

/// A step's local truncation error on each store, in the state's units, and the order its error
/// grows with: 1 on a segment's first step and 2 after it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Error {
    pub(crate) by_store: Vec<f64>,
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
    modes: Option<Modes>,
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
enum Kind {
    Modes { modes: Modes, scalars: Scalars },
    Block(Block),
}

impl Island {
    /// An island of stores with these capacitances, each above 0.
    pub(crate) fn new(farad: Vec<f64>) -> Island {
        debug_assert!(farad.iter().all(|&c| c > 0.0 && c.is_finite()));
        Island {
            farad,
            block_only: false,
            fit: None,
            stepped: None,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.farad.len()
    }

    pub(crate) fn farad(&self) -> &[f64] {
        &self.farad
    }

    /// A step of `h_ps` with the island's admittance `y`, k by k and row-major. The fit is
    /// reused while the bits of `y` repeat, and the step while `h_ps` repeats too. `None` when
    /// the step cannot be taken in `f64`: a mode that grows past it, or a `y` that is not
    /// finite.
    pub(crate) fn step(&mut self, y: &[f64], h_ps: u64) -> Option<Step<'_>> {
        let k = self.len();
        assert_eq!(
            y.len(),
            k * k,
            "an island of {k} stores takes a {k} by {k} admittance"
        );
        assert!(h_ps > 0, "a step is at least 1 ps");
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
                .flatten(),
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

    /// How the drive moved from `from` to `to`: `(to' - from') - A (to - from)`.
    fn drive_change(&self, from: Point<'_>, to: Point<'_>) -> Vec<f64> {
        let k = self.k();
        let moved: Vec<f64> = to
            .state
            .iter()
            .zip(from.state)
            .map(|(t, f)| t - f)
            .collect();
        let mut out = vec![0.0; k];
        dense::apply(k, &self.fit.a, &moved, &mut out);
        for (out, (t, f)) in out.iter_mut().zip(to.slope.iter().zip(from.slope)) {
            *out = (t - f) - *out;
        }
        out
    }

    /// The step's companion from its start.
    pub(crate) fn companion(&self, start: Point<'_>) -> Companion<'s> {
        let k = self.k();
        let source = match &self.stepped.kind {
            Kind::Modes { modes, scalars } => {
                let y0 = modes.to_modes(start.state);
                let s0 = modes.to_modes(start.slope);
                let r: Vec<f64> = (0..k)
                    .map(|m| scalars.g[m] * y0[m] + scalars.q[m] * s0[m])
                    .collect();
                modes.to_charges(&r).iter().map(|s| -s).collect()
            }
            Kind::Block(block) => {
                let (mut held, mut moving) = (vec![0.0; k], vec![0.0; k]);
                dense::apply(k, &self.stepped.conductance, start.state, &mut held);
                dense::apply(k, &block.m, start.slope, &mut moving);
                held.iter().zip(&moving).map(|(h, m)| -(h + m)).collect()
            }
        };
        Companion {
            conductance: &self.stepped.conductance,
            source,
        }
    }

    /// The step's local truncation error, from its start, the point before it if the segment
    /// has one, and its end.
    pub(crate) fn error(
        &self,
        start: Point<'_>,
        before: Option<Before<'_>>,
        end: Point<'_>,
    ) -> Error {
        let change = self.drive_change(start, end);
        let h = self.stepped.h;
        let (difference, scale, order) = match before {
            None => (change, 1.0, 1),
            Some(before) => {
                let last = self.drive_change(before.point, start);
                let ratio = self.stepped.h_ps as f64 / before.h_ps as f64;
                let h1 = before.h_ps as f64 / 1e12;
                let v: Vec<f64> = change
                    .iter()
                    .zip(&last)
                    .map(|(c, l)| c - ratio * l)
                    .collect();
                (v, h / (3.0 * (h + h1)), 2)
            }
        };
        let by_store = self.weigh(&difference, order);
        Error {
            by_store: by_store.iter().map(|e| e * scale).collect(),
            order,
        }
    }

    /// `h (phi1 - phi2) v` for order 1, and `h phi2 v` for order 2.
    fn weigh(&self, v: &[f64], order: u32) -> Vec<f64> {
        let k = self.k();
        match &self.stepped.kind {
            Kind::Modes { modes, scalars } => {
                let weights = if order == 1 { &scalars.d } else { &scalars.p };
                let modal: Vec<f64> = modes
                    .to_modes(v)
                    .iter()
                    .zip(weights)
                    .map(|(v, w)| v * w)
                    .collect();
                modes.to_stores(&modal)
            }
            Kind::Block(block) => {
                let matrix = if order == 1 { &block.d } else { &block.p };
                let mut out = vec![0.0; k];
                dense::apply(k, matrix, v, &mut out);
                out
            }
        }
    }

    /// The step's closed form from its start to its end, once its solve has landed.
    pub(crate) fn path(&self, start: Point<'_>, end: Point<'_>) -> Path<'s> {
        let h = self.stepped.h;
        let rate: Vec<f64> = self
            .drive_change(start, end)
            .iter()
            .map(|change| change / h)
            .collect();
        match &self.stepped.kind {
            Kind::Modes { modes, .. } => Path::modal(self.stepped.h_ps, modes, start, &rate),
            Kind::Block(block) => {
                Path::block(self.stepped.h_ps, (&self.fit.a, &block.ladder), start, rate)
            }
        }
    }
}
