//! The modal form, for a symmetric `Y`. With `D = diag(sqrt(C))`, `S = D^-1 Y D^-1` is
//! symmetric, so cyclic Jacobi rotations give `S = Q L Q^T` with `Q` orthogonal and `L`
//! diagonal. Then `A = -D^-1 Q L Q^T D`, and each function of `A h` is the same function of
//! `-l h` on each mode. A step of a new `h` then costs one exponential and one `expm1` per mode,
//! from the `libm` crate, which gives the same bits on every target.

use super::INVERSE_FACTORIAL as FACTORIAL;
use super::Lanes;
use super::dense;

/// Jacobi converges quadratically, so a 6 by 6 island settles in under ten sweeps. More than
/// this means a matrix that is not finite.
const MOST_SWEEPS: usize = 64;

/// Below this `|z|` the phi functions are summed as series, since `expm1(z) - z` and
/// `e^z - phi1(z)` lose too many bits to cancellation there.
const SERIES: f64 = 1.0;

/// The series' last term. At `|z| <= SERIES` the first term left out is under `1 / 19!`,
/// 8.2e-18.
const SERIES_DEGREE: usize = 16;

const _: () = assert!(SERIES_DEGREE + 4 < FACTORIAL.len());

/// The island's modes, slowest first.
#[derive(Clone, Debug)]
pub(super) struct Modes {
    k: usize,
    /// The eigenvalues of `S`, ascending, so each mode decays as `e^(-l t)`.
    pub(super) lambda: Vec<f64>,
    /// `Q^T D`: row `m` reads mode `m`'s coordinate from the stores' states.
    pub(super) into: Vec<f64>,
    /// `D^-1 Q`: row `i` reads store `i`'s state from the modes' coordinates.
    pub(super) out: Vec<f64>,
}

impl Modes {
    /// `None` when Jacobi does not settle or a number is not finite. `y` must be symmetric.
    pub(super) fn new(farad: &[f64], y: &[f64]) -> Option<Modes> {
        let k = farad.len();
        let d: Vec<f64> = farad.iter().map(|c| c.sqrt()).collect();
        // `d_i d_j` is the same product either way round, so `s` is symmetric bit for bit.
        let mut s: Vec<f64> = (0..k * k)
            .map(|idx| y[idx] / (d[idx / k] * d[idx % k]))
            .collect();
        let mut q = dense::identity(k);
        jacobi(k, &mut s, &mut q)?;
        let mut order: Vec<usize> = (0..k).collect();
        order.sort_by(|&a, &b| s[a * k + a].total_cmp(&s[b * k + b]).then(a.cmp(&b)));
        let lambda: Vec<f64> = order.iter().map(|&m| s[m * k + m]).collect();
        let mut into = vec![0.0; k * k];
        let mut out = vec![0.0; k * k];
        for (m, &column) in order.iter().enumerate() {
            for i in 0..k {
                into[m * k + i] = q[i * k + column] * d[i];
                out[i * k + m] = q[i * k + column] / d[i];
            }
        }
        let finite = [&lambda, &into, &out]
            .iter()
            .all(|v| v.iter().all(|v| v.is_finite()));
        finite.then_some(Modes {
            k,
            lambda,
            into,
            out,
        })
    }

    /// The modes' coordinates of a vector of the stores.
    pub(super) fn to_modes(&self, v: &[f64]) -> Lanes {
        let mut out = Lanes::filled(self.k);
        dense::apply(self.k, &self.into, v, &mut out);
        out
    }

    /// The stores' vector of the modes' coordinates.
    pub(super) fn to_stores(&self, v: &[f64]) -> Lanes {
        let mut out = Lanes::filled(self.k);
        dense::apply(self.k, &self.out, v, &mut out);
        out
    }

    /// `C x` of a stores' vector from its modes' coordinates `v`: `D Q v`, or `into^T v`.
    pub(super) fn to_charges(&self, v: &[f64]) -> Lanes {
        let mut out = Lanes::filled(self.k);
        dense::apply_transposed(self.k, &self.into, v, &mut out);
        out
    }

    /// The least and the greatest of each store's value over the vectors whose coordinate on
    /// each mode `m` lies in `ranges[m]`, each mode taken on its own.
    pub(super) fn span(&self, ranges: &[(f64, f64)]) -> Lanes<(f64, f64)> {
        let k = self.k;
        (0..k)
            .map(|i| {
                let (mut lo, mut hi) = (0.0, 0.0);
                for (&out, &(a, b)) in self.out[i * k..(i + 1) * k].iter().zip(ranges) {
                    let (a, b) = (out * a, out * b);
                    let (least, most) = if a < b { (a, b) } else { (b, a) };
                    lo += least;
                    hi += most;
                }
                (lo, hi)
            })
            .collect()
    }

    /// The scalars of a step of `h` seconds, and its conductance `D Q diag(g) Q^T D`. `None`
    /// when a mode grows past `f64`, or the conductance does, as on a large store at a short
    /// step.
    pub(super) fn step(&self, h: f64) -> Option<(Scalars, Vec<f64>)> {
        let k = self.k;
        let mut scalars = Scalars::default();
        for &lambda in &self.lambda {
            let z = -lambda * h;
            let Phis {
                e,
                phi1,
                phi2,
                phi1_minus_phi2,
            } = phis(z);
            let (w2, w3) = bends(z, e);
            scalars.e.push(e);
            scalars.w2.push(h * h * h * w2);
            scalars.w3.push(h * h * h * h * w3);
            scalars.d.push(h * phi1_minus_phi2);
            scalars.g.push(phi1 / (h * phi2));
            scalars.q.push(phi1_minus_phi2 / phi2);
        }
        let mut conductance = vec![0.0; k * k];
        for i in 0..k {
            for j in 0..k {
                let mut sum = 0.0;
                for m in 0..k {
                    sum += self.into[m * k + i] * scalars.g[m] * self.into[m * k + j];
                }
                conductance[i * k + j] = sum;
            }
        }
        let finite = [
            &scalars.e[..],
            &scalars.w2,
            &scalars.w3,
            &scalars.d,
            &scalars.g,
            &scalars.q,
            &conductance,
        ]
        .iter()
        .all(|v| v.iter().all(|v| v.is_finite()));
        finite.then_some((scalars, conductance))
    }
}

/// One step's functions of `-l h` on each mode.
#[derive(Clone, Debug, Default)]
pub(super) struct Scalars {
    /// `e^(-l h)`.
    pub(super) e: Lanes,
    /// `h^3 (phi2 - 2 phi3)`, the error of a step under a drive that departs from its chord by
    /// `s (s - h)`.
    pub(super) w2: Lanes,
    /// `h^4 (2 phi3 - 6 phi4)`, the error under one that departs by `s^2 (s - h)`.
    pub(super) w3: Lanes,
    /// `h (phi1 - phi2)`.
    pub(super) d: Lanes,
    /// The conductance, `phi1 / (h phi2)`, which is `1 / (h phi2) - l` without the cancellation.
    pub(super) g: Lanes,
    /// `(phi1 - phi2) / phi2`, the source's weight on the drive at the step's start.
    pub(super) q: Lanes,
}

/// `e^z`, `phi1(z) = (e^z - 1) / z`, `phi2(z) = (e^z - 1 - z) / z^2` and their difference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Phis {
    pub(super) e: f64,
    pub(super) phi1: f64,
    pub(super) phi2: f64,
    pub(super) phi1_minus_phi2: f64,
}

pub(super) fn phis(z: f64) -> Phis {
    if z.abs() < SERIES {
        // phi1 = sum z^j / (j+1)!, phi2 = sum z^j / (j+2)!, and their difference
        // sum z^j (j+1) / (j+2)!, each by Horner's rule.
        let (mut phi1, mut phi2, mut diff) = (0.0, 0.0, 0.0);
        for j in (0..=SERIES_DEGREE).rev() {
            phi1 = phi1 * z + FACTORIAL[j + 1];
            phi2 = phi2 * z + FACTORIAL[j + 2];
            diff = diff * z + (j + 1) as f64 * FACTORIAL[j + 2];
        }
        return Phis {
            e: libm::exp(z),
            phi1,
            phi2,
            phi1_minus_phi2: diff,
        };
    }
    let e = libm::exp(z);
    let phi1 = libm::expm1(z) / z;
    Phis {
        e,
        phi1,
        phi2: (phi1 - 1.0) / z,
        phi1_minus_phi2: (e - phi1) / z,
    }
}

/// `phi2 - 2 phi3` and `2 phi3 - 6 phi4` at `z`, from `e = e^z`. Each is the integral of
/// `e^(z (1 - u))` against `u (1 - u)` or `u^2 (1 - u)` over `[0, 1]`, so it keeps its sign. They
/// are written in `e^z` and powers of `z`, since `phi2 - 2 phi3` is `1 / z^2` where each of
/// `phi2` and `2 phi3` is near `-1 / z`, and their difference would lose `|z|` of its bits.
pub(super) fn bends(z: f64, e: f64) -> (f64, f64) {
    if z.abs() < SERIES {
        // sum z^j (j+1) / (j+3)! and sum z^j 2 (j+1) / (j+4)!, by Horner's rule.
        let (mut w2, mut w3) = (0.0, 0.0);
        for j in (0..=SERIES_DEGREE).rev() {
            let weight = (j + 1) as f64;
            w2 = w2 * z + weight * FACTORIAL[j + 3];
            w3 = w3 * z + 2.0 * weight * FACTORIAL[j + 4];
        }
        return (w2, w3);
    }
    // ((z - 2) e^z + z + 2) / z^3 and ((2 z - 6) e^z + z^2 + 4 z + 6) / z^4, over z^2 last so
    // a stiff mode does not overflow z^4.
    let r = 1.0 / z;
    let zz = z * z;
    (
        ((1.0 - 2.0 * r) * e + 1.0 + 2.0 * r) / zz,
        ((2.0 * r - 6.0 * r * r) * e + 1.0 + 4.0 * r + 6.0 * r * r) / zz,
    )
}

/// `phi2 - phi1 / 2` and `phi3 - phi2 / 2` at `z`. A mode's integral over a piece of `T` that
/// starts at `y` with slope `y'` and drive rate `r` is `y T + y' T^2 phi2 + r T^3 phi3`, and the
/// trapezoid through its ends is `T / 2` times `2 y + y' T phi1 + r T^2 phi2`, so the closed form
/// leaves the trapezoid by `y' T^2 (phi2 - phi1 / 2) + r T^3 (phi3 - phi2 / 2)`. Both are
/// `N / z^2` and `N / z^3` with `N = e^z (1 - z / 2) - 1 - z / 2`, whose terms cancel to the
/// third order near 0, so there they are summed as series.
pub(super) fn trapezoid_misses(z: f64) -> (f64, f64) {
    if z.abs() < SERIES {
        // sum -j / (2 (j+2)!) z^j and sum -(j+1) / (2 (j+3)!) z^j, by Horner's rule.
        let (mut slope, mut rate) = (0.0, 0.0);
        for j in (0..=SERIES_DEGREE).rev() {
            slope = slope * z - 0.5 * j as f64 * FACTORIAL[j + 2];
            rate = rate * z - 0.5 * (j + 1) as f64 * FACTORIAL[j + 3];
        }
        return (slope, rate);
    }
    let n = libm::exp(z) * (1.0 - 0.5 * z) - 1.0 - 0.5 * z;
    let slope = n / (z * z);
    (slope, slope / z)
}

/// Diagonalizes the symmetric `s` in place by cyclic Jacobi rotations, in a fixed order, and
/// gathers the rotations in `q`, whose columns become the eigenvectors. An off-diagonal entry
/// too small to move either diagonal entry it couples is set to zero, so small eigenvalues keep
/// their relative accuracy.
fn jacobi(k: usize, s: &mut [f64], q: &mut [f64]) -> Option<()> {
    for _ in 0..MOST_SWEEPS {
        let mut off = 0.0;
        for p in 0..k {
            for r in p + 1..k {
                off += s[p * k + r].abs();
            }
        }
        if off == 0.0 {
            return Some(());
        }
        if !off.is_finite() {
            return None;
        }
        for p in 0..k {
            for r in p + 1..k {
                rotate(k, s, q, p, r);
            }
        }
    }
    None
}

/// One rotation that zeroes `s[p][r]`, after Numerical Recipes' `jacobi`.
fn rotate(k: usize, s: &mut [f64], q: &mut [f64], p: usize, r: usize) {
    let apr = s[p * k + r];
    if apr == 0.0 {
        return;
    }
    let (app, arr) = (s[p * k + p], s[r * k + r]);
    let g = 100.0 * apr.abs();
    if app.abs() + g == app.abs() && arr.abs() + g == arr.abs() {
        s[p * k + r] = 0.0;
        s[r * k + p] = 0.0;
        return;
    }
    let diff = arr - app;
    let t = if diff.abs() + g == diff.abs() {
        apr / diff
    } else {
        let theta = 0.5 * diff / apr;
        let t = 1.0 / (theta.abs() + (1.0 + theta * theta).sqrt());
        if theta < 0.0 { -t } else { t }
    };
    let c = 1.0 / (1.0 + t * t).sqrt();
    let sn = t * c;
    let tau = sn / (1.0 + c);
    let shift = t * apr;
    s[p * k + p] = app - shift;
    s[r * k + r] = arr + shift;
    s[p * k + r] = 0.0;
    s[r * k + p] = 0.0;
    for j in 0..k {
        if j == p || j == r {
            continue;
        }
        let (gp, hr) = (s[j * k + p], s[j * k + r]);
        let np = gp - sn * (hr + gp * tau);
        let nr = hr + sn * (gp - hr * tau);
        s[j * k + p] = np;
        s[p * k + j] = np;
        s[j * k + r] = nr;
        s[r * k + j] = nr;
    }
    for j in 0..k {
        let (gp, hr) = (q[j * k + p], q[j * k + r]);
        q[j * k + p] = gp - sn * (hr + gp * tau);
        q[j * k + r] = hr + sn * (gp - hr * tau);
    }
}
