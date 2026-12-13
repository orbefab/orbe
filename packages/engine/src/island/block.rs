//! The block form, for any `A`. `e^(A d)`, `d phi1(A d)` and `d^2 phi2(A d)` are the top block
//! row of the exponential of `[[A, I, 0], [0, 0, I], [0, 0, 0]] d`. That exponential is taken by
//! scaling and squaring a Taylor polynomial of fixed degree, with the known blocks left out of
//! the products: each squaring is three k by k products, not one 3k by 3k one. Plus, minus,
//! times and divide only, so every target gives the same bits.

use super::INVERSE_FACTORIAL;
use super::dense::{self, Lu};

/// The Taylor polynomial's degree. At `‖A d‖ <= THETA` the first term it leaves out is under
/// `THETA^15 / 15!`, 2.3e-17.
pub(super) const DEGREE: usize = 14;
pub(super) const THETA: f64 = 0.5;

/// A step has at least this many squarings, so its ladder has cells of `h / 64` that a path
/// samples.
pub(super) const SAMPLED: u32 = 6;

/// More squarings than this means `‖A h‖` is over `2^100`, beyond any circuit's stiffness.
const MOST_SQUARINGS: u32 = 100;

const _: () = assert!(DEGREE + 4 < INVERSE_FACTORIAL.len());

/// `e^(A d)`, `d phi1(A d)` and `d^2 phi2(A d)` at `d = delta0 * 2^j` for every `j` from 0 to
/// `squarings`, so `h` at the top. Moving a state of the island by `d` from a point where its
/// drive is `b` is `x <- E x + F1 b + F2 b'`, with `b'` the drive's rate.
#[derive(Clone, Debug)]
pub(super) struct Ladder {
    k: usize,
    pub(super) squarings: u32,
    pub(super) delta0: f64,
    /// Level `j` holds `E`, `F1` and `F2`, k by k each, from `j * 3 k^2`.
    levels: Vec<f64>,
    /// `W2` and `W3` at `delta0`, k by k each, as [`Ladder::bent`] takes them.
    bends: Vec<f64>,
}

impl Ladder {
    /// `None` when `A h` is not finite, too stiff to scale, or a level is not finite.
    pub(super) fn new(k: usize, a: &[f64], h: f64) -> Option<Ladder> {
        let mut scaled = dense::norm(k, a) * h;
        if !scaled.is_finite() {
            return None;
        }
        let mut squarings = 0;
        let mut delta0 = h;
        while scaled > THETA || squarings < SAMPLED {
            scaled *= 0.5;
            delta0 *= 0.5;
            squarings += 1;
            if squarings > MOST_SQUARINGS {
                return None;
            }
        }
        let n = k * k;
        let mut levels = vec![0.0; (squarings as usize + 1) * 3 * n];
        let mut bends = vec![0.0; 2 * n];
        taylor(k, a, delta0, &mut levels[..3 * n], &mut bends);
        let mut delta = delta0;
        let mut ei = vec![0.0; n];
        for j in 0..squarings as usize {
            let (done, next) = levels.split_at_mut((j + 1) * 3 * n);
            let level = &done[j * 3 * n..];
            let (e, f) = level.split_at(n);
            let (f1, f2) = f.split_at(n);
            let (e2, f) = next[..3 * n].split_at_mut(n);
            let (f1_2, f2_2) = f.split_at_mut(n);
            ei.copy_from_slice(e);
            for i in 0..k {
                ei[i * k + i] += 1.0;
            }
            dense::mul(k, e, e, e2);
            dense::mul(k, &ei, f1, f1_2);
            dense::mul(k, &ei, f2, f2_2);
            for (out, f1) in f2_2.iter_mut().zip(f1) {
                *out += delta * f1;
            }
            delta *= 2.0;
        }
        let finite = levels.iter().chain(&bends).all(|v| v.is_finite());
        finite.then_some(Ladder {
            k,
            squarings,
            delta0,
            levels,
            bends,
        })
    }

    /// `W2 v = int_0^h e^(A (h - s)) s (h - s) ds v`, and with `twice` also
    /// `W3 v = int_0^h e^(A (h - s)) s^2 (h - s) ds v`. Each doubles up the ladder as
    /// `W2(2d) = (E + I) W2 + d F1^2` and `W3(2d) = (E + I) W3 + d (2 F1 F2 + W2)` at `d`, which
    /// on a stiff mode add terms of one sign where `h F2 - 2 F3` would cancel them. Applied to `v`
    /// level by level, so each costs k by k products with a vector, not with a matrix.
    pub(super) fn bent(&self, v: &[f64], twice: bool) -> (Vec<f64>, Option<Vec<f64>>) {
        let k = self.k;
        let (w2_0, w3_0) = self.bends.split_at(k * k);
        let mut w2 = vec![0.0; k];
        dense::apply(k, w2_0, v, &mut w2);
        let mut w3 = twice.then(|| {
            let mut out = vec![0.0; k];
            dense::apply(k, w3_0, v, &mut out);
            out
        });
        let [mut f1v, mut f1f1v, mut f2v, mut f1f2v, mut moved] = [(); 5].map(|_| vec![0.0; k]);
        let mut d = self.delta0;
        for j in 0..self.squarings {
            let (e, f1, f2) = self.level(j);
            dense::apply(k, f1, v, &mut f1v);
            dense::apply(k, f1, &f1v, &mut f1f1v);
            if let Some(w3) = &mut w3 {
                dense::apply(k, f2, v, &mut f2v);
                dense::apply(k, f1, &f2v, &mut f1f2v);
                dense::apply(k, e, w3, &mut moved);
                for i in 0..k {
                    w3[i] = moved[i] + w3[i] + d * (2.0 * f1f2v[i] + w2[i]);
                }
            }
            dense::apply(k, e, &w2, &mut moved);
            for i in 0..k {
                w2[i] = moved[i] + w2[i] + d * f1f1v[i];
            }
            d *= 2.0;
        }
        (w2, w3)
    }

    /// `E`, `F1` and `F2` at `delta0 * 2^j`.
    pub(super) fn level(&self, j: u32) -> (&[f64], &[f64], &[f64]) {
        let n = self.k * self.k;
        let level = &self.levels[j as usize * 3 * n..(j as usize + 1) * 3 * n];
        let (e, f) = level.split_at(n);
        let (f1, f2) = f.split_at(n);
        (e, f1, f2)
    }

    /// `E`, `F1` and `F2` at `h`.
    pub(super) fn top(&self) -> (&[f64], &[f64], &[f64]) {
        self.level(self.squarings)
    }

    /// Moves the state `x` and slope `s` on by level `j`'s step, `d`, with the drive's rate
    /// `rate`: `x + F1 s + F2 b'` and `E s + F1 b'`, as `x(t) = x0 + t phi1(A t) x0' +
    /// t^2 phi2(A t) b'`.
    pub(super) fn advance(&self, j: u32, rate: &[f64], x: &mut [f64], s: &mut [f64]) {
        let k = self.k;
        let (e, f1, f2) = self.level(j);
        let mut next_x = vec![0.0; k];
        let mut next_s = vec![0.0; k];
        for i in 0..k {
            let row = i * k..(i + 1) * k;
            next_x[i] = x[i] + dense::dot(&f1[row.clone()], s) + dense::dot(&f2[row.clone()], rate);
            next_s[i] = dense::dot(&e[row.clone()], s) + dense::dot(&f1[row], rate);
        }
        x.copy_from_slice(&next_x);
        s.copy_from_slice(&next_s);
    }

    /// The state and slope `t` seconds into the step, from the state `x0` and slope `s0` at its
    /// start, the drive's rate `rate`, and `A`. The ladder's levels cover `t` to its last whole
    /// `delta0`, and a Taylor series in `t` the rest, where `‖A t‖ <= THETA`.
    pub(super) fn state_at(
        &self,
        a: &[f64],
        (x0, s0): (&[f64], &[f64]),
        rate: &[f64],
        t: f64,
    ) -> (Vec<f64>, Vec<f64>) {
        let k = self.k;
        let whole = (t / self.delta0).max(0.0);
        let most = (1u128 << self.squarings) as f64;
        let cells = if whole >= most {
            1u128 << self.squarings
        } else {
            whole as u128
        };
        let (mut x, mut s) = (x0.to_vec(), s0.to_vec());
        let mut at = 0.0;
        for j in (0..=self.squarings).rev() {
            if cells & (1u128 << j) != 0 {
                self.advance(j, rate, &mut x, &mut s);
                at += self.delta0 * (1u128 << j) as f64;
            }
        }
        let rest = (t - at).max(0.0);
        // The state's derivatives at `at`: x, x', x'' = A x' + b', and A times the last from
        // there on.
        let mut derivative = vec![x, s];
        let mut next = vec![0.0; k];
        for j in 2..=DEGREE + 1 {
            dense::apply(k, a, &derivative[j - 1], &mut next);
            if j == 2 {
                for (n, r) in next.iter_mut().zip(rate) {
                    *n += r;
                }
            }
            derivative.push(next.clone());
        }
        let series = |from: usize| -> Vec<f64> {
            let mut sum = vec![0.0; k];
            for j in (0..=DEGREE).rev() {
                for (s, d) in sum.iter_mut().zip(&derivative[from + j]) {
                    *s = *s * rest / (j + 1) as f64 + d;
                }
            }
            sum
        };
        (series(0), series(1))
    }
}

/// The Taylor polynomials of `E`, `F1` and `F2` at `d`, written to `out` as one level, and of
/// `W2` and `W3`, written to `bends`.
fn taylor(k: usize, a: &[f64], d: f64, out: &mut [f64], bends: &mut [f64]) {
    let n = k * k;
    let x: Vec<f64> = a.iter().map(|a| a * d).collect();
    let mut powers = vec![dense::identity(k)];
    for j in 1..=DEGREE {
        let mut next = vec![0.0; n];
        dense::mul(k, &powers[j - 1], &x, &mut next);
        powers.push(next);
    }
    let (e, f) = out.split_at_mut(n);
    let (f1, f2) = f.split_at_mut(n);
    let (w2, w3) = bends.split_at_mut(n);
    // The smallest terms first, so they are not lost against the largest. `W2` is
    // `d^3 sum X^j (j + 1) / (j + 3)!` and `W3` is `d^4 sum X^j 2 (j + 1) / (j + 4)!`.
    for idx in 0..n {
        let (mut se, mut s1, mut s2) = (0.0, 0.0, 0.0);
        let (mut sw2, mut sw3) = (0.0, 0.0);
        for j in (0..=DEGREE).rev() {
            let p = powers[j][idx];
            se += p * INVERSE_FACTORIAL[j];
            s1 += p * INVERSE_FACTORIAL[j + 1];
            s2 += p * INVERSE_FACTORIAL[j + 2];
            let weight = (j + 1) as f64;
            sw2 += p * (weight * INVERSE_FACTORIAL[j + 3]);
            sw3 += p * (2.0 * weight * INVERSE_FACTORIAL[j + 4]);
        }
        e[idx] = se;
        f1[idx] = s1 * d;
        f2[idx] = s2 * d * d;
        w2[idx] = sw2 * d * d * d;
        w3[idx] = sw3 * d * d * d * d;
    }
}

/// What a step of `h` in the block form needs, beyond its conductance.
#[derive(Clone, Debug)]
pub(super) struct Block {
    pub(super) ladder: Ladder,
    /// `h (phi1 - phi2)`, which a segment's first two steps' error reads.
    pub(super) d: Vec<f64>,
    /// `C (h phi2)^-1 h (phi1 - phi2)`, the source's weight on the slope at the start.
    pub(super) m: Vec<f64>,
}

impl Block {
    /// The step and its conductance, `C (h phi2)^-1 phi1`. That is `C ((h phi2)^-1 + A)` without
    /// adding a stiff `A` to a matrix near its negative.
    pub(super) fn new(k: usize, a: &[f64], farad: &[f64], h: f64) -> Option<(Block, Vec<f64>)> {
        let ladder = Ladder::new(k, a, h)?;
        let (_, f1, f2) = ladder.top();
        let p: Vec<f64> = f2.iter().map(|f2| f2 / h).collect();
        let d: Vec<f64> = f1.iter().zip(&p).map(|(f1, p)| f1 - p).collect();
        let phi1: Vec<f64> = f1.iter().map(|f1| f1 / h).collect();
        let lu = Lu::new(k, &p)?;
        let scale = |m: Vec<f64>| -> Vec<f64> {
            m.iter()
                .enumerate()
                .map(|(idx, m)| farad[idx / k] * m)
                .collect()
        };
        let conductance = scale(lu.solve_matrix(&phi1));
        let m = scale(lu.solve_matrix(&d));
        let finite = [&conductance, &m]
            .iter()
            .all(|m| m.iter().all(|v| v.is_finite()));
        finite.then_some((Block { ladder, d, m }, conductance))
    }
}
