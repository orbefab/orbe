//! B-spline curves and surfaces, with or without weights.

use crate::math::{V3, v3};

/// The highest degree read. Real files stay under 25.
pub const MAX_DEGREE: usize = 25;
const N: usize = MAX_DEGREE + 1;

/// One direction's degree and knots, each knot written as often as it counts.
#[derive(Clone, Debug)]
pub struct Knots {
    pub degree: usize,
    pub knots: Vec<f64>,
}

impl Knots {
    /// Checks that `count` control points fit. Knots only just out of order are put in order.
    pub fn new(degree: usize, mut knots: Vec<f64>, count: usize) -> Option<Knots> {
        if degree == 0
            || degree > MAX_DEGREE
            || count <= degree
            || knots.len() != count + degree + 1
        {
            return None;
        }
        for i in 1..knots.len() {
            if knots[i] < knots[i - 1] {
                knots[i] = knots[i - 1];
            }
        }
        let k = Knots { degree, knots };
        let (a, b) = k.domain();
        (b > a).then_some(k)
    }

    /// Knots spelled as distinct values with how often each counts.
    pub fn spelled(degree: usize, counts: &[f64], values: &[f64], points: usize) -> Option<Knots> {
        if counts.len() != values.len() {
            return None;
        }
        let mut knots = Vec::new();
        for (n, v) in counts.iter().zip(values) {
            if !(0.0..=1e6).contains(n) || knots.len() + *n as usize > points + degree + 1 {
                return None;
            }
            knots.extend(std::iter::repeat_n(*v, *n as usize));
        }
        Knots::new(degree, knots, points)
    }

    /// The knots a file leaves out: evenly spaced, clamped at the ends, or one Bezier piece
    /// after another.
    pub fn implied(kind: Implied, degree: usize, points: usize) -> Option<Knots> {
        if degree == 0 || points <= degree {
            return None;
        }
        let n = points + degree + 1;
        let knots = match kind {
            Implied::Uniform => (0..n).map(|i| i as f64 - degree as f64).collect(),
            Implied::Clamped => (0..n)
                .map(|i| (i.clamp(degree, points) - degree) as f64)
                .collect(),
            Implied::Bezier => {
                if !(points - 1).is_multiple_of(degree) {
                    return None;
                }
                (0..n)
                    .map(|i| (i.saturating_sub(1) / degree).min((points - 1) / degree) as f64)
                    .collect()
            }
        };
        Knots::new(degree, knots, points)
    }

    pub fn domain(&self) -> (f64, f64) {
        let n = self.knots.len();
        (self.knots[self.degree], self.knots[n - 1 - self.degree])
    }

    /// The distinct knots inside the domain, ends included.
    pub fn breaks(&self) -> Vec<f64> {
        let (a, b) = self.domain();
        let gap = (b - a) * 1e-9;
        let mut out = vec![a];
        for k in &self.knots {
            if *k > out[out.len() - 1] + gap && *k < b - gap {
                out.push(*k);
            }
        }
        out.push(b);
        out
    }

    fn span(&self, t: f64) -> usize {
        let hi = self.knots.len() - self.degree - 2;
        let i = self.knots.partition_point(|k| *k <= t);
        let mut s = i.saturating_sub(1).clamp(self.degree, hi);
        while s > self.degree && self.knots[s] >= self.knots[s + 1] {
            s -= 1;
        }
        s
    }

    /// The first control point that counts at `t`, each one's share, and how the shares change.
    fn basis(&self, t: f64) -> (usize, [f64; N], [f64; N]) {
        let p = self.degree;
        let s = self.span(t);
        let k = &self.knots;
        let mut b = [0.0; N];
        let mut lower = [0.0; N];
        b[0] = 1.0;
        for d in 1..=p {
            if d == p {
                lower = b;
            }
            let mut saved = 0.0;
            for r in 0..d {
                let right = k[s + r + 1] - t;
                let left = t - k[s + 1 + r - d];
                let sum = right + left;
                let q = if sum == 0.0 { 0.0 } else { b[r] / sum };
                b[r] = saved + right * q;
                saved = left * q;
            }
            b[d] = saved;
        }
        let mut db = [0.0; N];
        for (r, db) in db.iter_mut().enumerate().take(p + 1) {
            let share = |j: usize| {
                let w = k[s + j] - k[s + j - p];
                if w == 0.0 { 0.0 } else { p as f64 / w }
            };
            if r > 0 {
                *db += lower[r - 1] * share(r);
            }
            if r < p {
                *db -= lower[r] * share(r + 1);
            }
        }
        (s - p, b, db)
    }
}

/// The knots a file implies by a record's name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Implied {
    Uniform,
    Clamped,
    Bezier,
}

/// A control point times its weight, and the weight.
type P4 = (V3, f64);

fn weigh(points: &[V3], weights: Option<&[f64]>) -> Option<Vec<P4>> {
    match weights {
        None => Some(points.iter().map(|p| (*p, 1.0)).collect()),
        Some(w) if w.len() == points.len() && w.iter().all(|w| *w > 0.0) => {
            Some(points.iter().zip(w).map(|(p, w)| (*p * *w, *w)).collect())
        }
        Some(_) => None,
    }
}

#[derive(Clone, Debug)]
pub struct SplineCurve {
    pub knots: Knots,
    points: Vec<P4>,
    pub closed: bool,
}

impl SplineCurve {
    pub fn new(knots: Knots, points: &[V3], weights: Option<&[f64]>) -> Option<SplineCurve> {
        if knots.knots.len() != points.len() + knots.degree + 1 {
            return None;
        }
        let mut c = SplineCurve {
            knots,
            points: weigh(points, weights)?,
            closed: false,
        };
        let (a, b) = c.knots.domain();
        let size = points.iter().map(|p| p.dist(points[0])).fold(0.0, f64::max);
        c.closed = c.eval(a).0.dist(c.eval(b).0) < 1e-6 * size.max(1e-3);
        Some(c)
    }

    /// The point at `t` and how fast it moves.
    pub fn eval(&self, t: f64) -> (V3, V3) {
        let (first, b, db) = self.knots.basis(t);
        let mut p = V3::default();
        let mut d = V3::default();
        let (mut w, mut dw) = (0.0, 0.0);
        for i in 0..=self.knots.degree {
            let (q, qw) = self.points[first + i];
            p = p + q * b[i];
            d = d + q * db[i];
            w += qw * b[i];
            dw += qw * db[i];
        }
        let at = p * (1.0 / w);
        (at, (d - at * dw) * (1.0 / w))
    }
}

#[derive(Clone, Debug)]
pub struct SplineSurface {
    pub u: Knots,
    pub v: Knots,
    points: Vec<P4>,
    nv: usize,
}

impl SplineSurface {
    /// `points` runs along v first.
    pub fn new(
        u: Knots,
        v: Knots,
        points: &[V3],
        weights: Option<&[f64]>,
    ) -> Option<SplineSurface> {
        let nu = u.knots.len() - u.degree - 1;
        let nv = v.knots.len() - v.degree - 1;
        if nu * nv != points.len() {
            return None;
        }
        Some(SplineSurface {
            u,
            v,
            points: weigh(points, weights)?,
            nv,
        })
    }

    /// The point and its slopes along u and v.
    pub fn eval(&self, u: f64, v: f64) -> (V3, V3, V3) {
        let (iu, bu, du) = self.u.basis(u);
        let (iv, bv, dv) = self.v.basis(v);
        let zero = v3(0.0, 0.0, 0.0);
        let (mut p, mut pu, mut pv) = (zero, zero, zero);
        let (mut w, mut wu, mut wv) = (0.0, 0.0, 0.0);
        for i in 0..=self.u.degree {
            let row = (iu + i) * self.nv + iv;
            let (mut q, mut qv) = (zero, zero);
            let (mut qw, mut qwv) = (0.0, 0.0);
            for j in 0..=self.v.degree {
                let (c, cw) = self.points[row + j];
                q = q + c * bv[j];
                qv = qv + c * dv[j];
                qw += cw * bv[j];
                qwv += cw * dv[j];
            }
            p = p + q * bu[i];
            pu = pu + q * du[i];
            pv = pv + qv * bu[i];
            w += qw * bu[i];
            wu += qw * du[i];
            wv += qwv * bu[i];
        }
        let k = 1.0 / w;
        let at = p * k;
        (at, (pu - at * wu) * k, (pv - at * wv) * k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter of the unit circle.
    fn quarter() -> SplineCurve {
        let k = Knots::spelled(2, &[3.0, 3.0], &[0.0, 1.0], 3).unwrap();
        let p = [v3(1.0, 0.0, 0.0), v3(1.0, 1.0, 0.0), v3(0.0, 1.0, 0.0)];
        SplineCurve::new(k, &p, Some(&[1.0, 0.5f64.sqrt(), 1.0])).unwrap()
    }

    #[test]
    fn a_weighted_curve_is_a_true_circle() {
        let c = quarter();
        for i in 0..=10 {
            let (p, d) = c.eval(f64::from(i) / 10.0);
            assert!((p.len() - 1.0).abs() < 1e-14);
            assert!(p.dot(d).abs() < 1e-13);
        }
    }

    #[test]
    fn slopes_match_small_steps() {
        let u = Knots::implied(Implied::Clamped, 3, 6).unwrap();
        let v = Knots::implied(Implied::Uniform, 2, 5).unwrap();
        let pts: Vec<V3> = (0..30)
            .map(|i| {
                let (a, b) = (f64::from(i / 5), f64::from(i % 5));
                v3(a, b + 0.1 * a * a, (a * 1.7 + b * b).rem_euclid(3.0))
            })
            .collect();
        let w: Vec<f64> = (0..30).map(|i| 1.0 + f64::from(i % 4) * 0.3).collect();
        let s = SplineSurface::new(u, v, &pts, Some(&w)).unwrap();
        let h = 1e-6;
        for (a, b) in [(0.3, 0.2), (1.5, 1.4), (2.9, 2.8)] {
            let (_, su, sv) = s.eval(a, b);
            let du = (s.eval(a + h, b).0 - s.eval(a - h, b).0) * (0.5 / h);
            let dv = (s.eval(a, b + h).0 - s.eval(a, b - h).0) * (0.5 / h);
            assert!(su.dist(du) < 1e-5 && sv.dist(dv) < 1e-5);
        }
    }

    #[test]
    fn knots_that_do_not_fit_are_refused() {
        assert!(Knots::spelled(3, &[4.0, 4.0], &[0.0, 1.0], 5).is_none());
        assert!(Knots::spelled(3, &[4.0, 4.0], &[1.0, 1.0], 4).is_none());
        assert!(Knots::spelled(3, &[1e9], &[1.0], 4).is_none());
        assert!(Knots::spelled(99, &[4.0, 4.0], &[0.0, 1.0], 4).is_none());
        assert_eq!(
            Knots::implied(Implied::Bezier, 3, 7).unwrap().knots,
            [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0]
        );
    }
}
