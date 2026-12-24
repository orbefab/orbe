//! Curves an edge runs along.

use crate::bspline::SplineCurve;
use crate::math::{Frame, TAU, V3, sin_cos, v3};

#[derive(Clone, Debug)]
pub enum Curve {
    Line {
        o: V3,
        d: V3,
    },
    /// Half axes along the frame's x and y. A circle has two alike.
    Ellipse {
        f: Frame,
        a: f64,
        b: f64,
    },
    Parabola {
        f: Frame,
        focal: f64,
    },
    Hyperbola {
        f: Frame,
        a: f64,
        b: f64,
    },
    Spline(Box<SplineCurve>),
    /// Straight pieces, one per unit of the parameter.
    Polyline(Vec<V3>),
}

impl Curve {
    /// The point at `t` and how fast it moves.
    pub fn eval(&self, t: f64) -> (V3, V3) {
        match self {
            Curve::Line { o, d } => (*o + *d * t, *d),
            Curve::Ellipse { f, a, b } => {
                let (s, c) = sin_cos(t);
                (
                    f.point(v3(a * c, b * s, 0.0)),
                    f.dir(v3(-a * s, b * c, 0.0)),
                )
            }
            Curve::Parabola { f, focal } => (
                f.point(v3(focal * t * t, 2.0 * focal * t, 0.0)),
                f.dir(v3(2.0 * focal * t, 2.0 * focal, 0.0)),
            ),
            Curve::Hyperbola { f, a, b } => {
                let (s, c) = (libm::sinh(t), libm::cosh(t));
                (f.point(v3(a * c, b * s, 0.0)), f.dir(v3(a * s, b * c, 0.0)))
            }
            Curve::Spline(s) => {
                let (lo, hi) = s.knots.domain();
                let t = if s.closed && !(lo..=hi).contains(&t) {
                    lo + (t - lo).rem_euclid(hi - lo)
                } else {
                    t.clamp(lo, hi)
                };
                s.eval(t)
            }
            Curve::Polyline(p) => {
                let t = self.period().map_or(t, |n| if t > n { t - n } else { t });
                let i = (t.max(0.0) as usize).min(p.len() - 2);
                let d = p[i + 1] - p[i];
                (p[i] + d * (t - i as f64), d)
            }
        }
    }

    /// After how much the curve repeats.
    pub fn period(&self) -> Option<f64> {
        match self {
            Curve::Ellipse { .. } => Some(TAU),
            Curve::Spline(s) if s.closed => {
                let (a, b) = s.knots.domain();
                Some(b - a)
            }
            Curve::Polyline(p) if p.len() > 3 && p[0].dist(p[p.len() - 1]) < 1e-9 => {
                Some((p.len() - 1) as f64)
            }
            _ => None,
        }
    }

    /// Where the curve starts and ends, when it does.
    pub fn domain(&self) -> Option<(f64, f64)> {
        match self {
            Curve::Ellipse { .. } => Some((0.0, TAU)),
            Curve::Spline(s) => Some(s.knots.domain()),
            Curve::Polyline(p) => Some((0.0, (p.len() - 1) as f64)),
            _ => None,
        }
    }

    /// Values between which the curve is smooth and never turns more than about a quarter.
    pub fn breaks(&self, from: f64, to: f64) -> Vec<f64> {
        let (lo, hi) = (from.min(to), from.max(to));
        let mut out = vec![lo];
        match self {
            Curve::Line { .. } => {}
            Curve::Ellipse { .. } => {
                let n = ((hi - lo) / (TAU / 8.0) - 1e-9).ceil().max(1.0);
                out.extend((1..n as usize).map(|i| lo + (hi - lo) * i as f64 / n));
            }
            Curve::Parabola { .. } | Curve::Hyperbola { .. } => {
                out.extend((1..4).map(|i| lo + (hi - lo) * f64::from(i) / 4.0));
            }
            Curve::Spline(s) => {
                let knots = s.knots.breaks();
                let span = knots[knots.len() - 1] - knots[0];
                let gap = span * 1e-6;
                // A closed curve may run on past its end, into the next turn.
                for turn in [-1.0, 0.0, 1.0] {
                    for w in knots.windows(2) {
                        // A piece can hold a turn and a half however few its control points are.
                        let n = if s.knots.degree == 1 { 1 } else { 2 };
                        for i in 0..n {
                            let k = w[0] + (w[1] - w[0]) * f64::from(i) / f64::from(n);
                            let k = k + turn * span;
                            if k > lo + gap && k < hi - gap {
                                out.push(k);
                            }
                        }
                    }
                }
            }
            Curve::Polyline(p) => {
                let n = p.len() as f64 - 1.0;
                for turn in [-1.0, 0.0, 1.0] {
                    for i in 0..p.len() - 1 {
                        let k = i as f64 + turn * n;
                        if k > lo + 1e-9 && k < hi - 1e-9 {
                            out.push(k);
                        }
                    }
                }
            }
        }
        out.push(hi);
        if from > to {
            out.reverse();
        }
        out
    }

    /// The value whose point is nearest to `p`.
    pub fn nearest(&self, p: V3) -> f64 {
        match self {
            Curve::Line { o, d } => (p - *o).dot(*d) / d.dot(*d),
            Curve::Ellipse { f, a, b } => {
                let l = f.local(p);
                let t = libm::atan2(l.y / b, l.x / a);
                if (a - b).abs() < 1e-12 * a {
                    t
                } else {
                    self.newton(p, t, None)
                }
            }
            Curve::Parabola { f, focal } => {
                let l = f.local(p);
                self.newton(p, l.y / (2.0 * focal), None)
            }
            Curve::Hyperbola { f, b, .. } => {
                let l = f.local(p);
                self.newton(p, libm::asinh(l.y / b), None)
            }
            Curve::Spline(s) => {
                let knots = s.knots.breaks();
                let domain = s.knots.domain();
                let n = (s.knots.degree + 1).clamp(3, 8).min(2000 / knots.len() + 2);
                let mut seeds = Vec::new();
                for w in knots.windows(2) {
                    for i in 0..n {
                        let t = w[0] + (w[1] - w[0]) * i as f64 / n as f64;
                        seeds.push((s.eval(t).0.dist(p), t));
                    }
                }
                seeds.push((s.eval(domain.1).0.dist(p), domain.1));
                best_seeds(&mut seeds)
                    .map(|t| self.newton(p, t, Some(domain)))
                    .map(|t| (self.eval(t).0.dist(p), t))
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map_or(domain.0, |b| b.1)
            }
            Curve::Polyline(line) => {
                let mut best = (f64::INFINITY, 0.0);
                for (i, w) in line.windows(2).enumerate() {
                    let d = w[1] - w[0];
                    let l = d.dot(d);
                    let k = if l > 0.0 {
                        ((p - w[0]).dot(d) / l).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let off = (w[0] + d * k).dist(p);
                    if off < best.0 {
                        best = (off, i as f64 + k);
                    }
                }
                best.1
            }
        }
    }

    /// Walks to the nearest point close by. A step that does not help is halved.
    fn newton(&self, p: V3, mut t: f64, domain: Option<(f64, f64)>) -> f64 {
        let (mut at, mut d) = self.eval(t);
        for _ in 0..30 {
            let l = d.dot(d);
            if l < 1e-300 {
                break;
            }
            let off = at.dist(p);
            let mut step = (p - at).dot(d) / l;
            let mut moved = false;
            for _ in 0..12 {
                let next = match domain {
                    Some((a, b)) => (t + step).clamp(a, b),
                    None => t + step,
                };
                let (q, qd) = self.eval(next);
                if q.dist(p) < off {
                    moved = (next - t).abs() > 1e-14 * (1.0 + t.abs());
                    (t, at, d) = (next, q, qd);
                    break;
                }
                step *= 0.5;
            }
            if !moved {
                break;
            }
        }
        t
    }
}

/// The few best places to start from, nearest first.
fn best_seeds(seeds: &mut [(f64, f64)]) -> impl Iterator<Item = f64> {
    let mut starts: Vec<(f64, f64)> = Vec::new();
    for i in 0..seeds.len() {
        let lower = |j: usize| seeds.get(j).is_none_or(|s| s.0 >= seeds[i].0);
        if (i == 0 || lower(i - 1)) && lower(i + 1) {
            starts.push(seeds[i]);
        }
    }
    starts.sort_by(|a, b| a.0.total_cmp(&b.0));
    starts.truncate(4);
    starts.into_iter().map(|s| s.1)
}

/// How closely straight pieces follow a curve.
#[derive(Clone, Copy, Debug)]
pub struct Tolerance {
    /// The furthest a piece may be off, in millimetres.
    pub chord: f64,
    /// The most the direction may turn over one piece, in radians.
    pub angle: f64,
}

/// Values from `from` to `to` between which straight pieces follow `eval` within `tol`. `breaks`
/// are values to start from, both ends included.
pub fn follow(
    eval: &dyn Fn(f64) -> (V3, V3),
    breaks: &[f64],
    tol: Tolerance,
    max: usize,
) -> Vec<f64> {
    let mut out = vec![breaks[0]];
    let cos = sin_cos(tol.angle).1;
    let half = sin_cos(tol.angle * 0.5).1;
    for w in breaks.windows(2) {
        let mut todo = vec![(w[0], eval(w[0]), w[1], eval(w[1]), 0)];
        while let Some((a, pa, b, pb, depth)) = todo.pop() {
            let m = 0.5 * (a + b);
            let pm = eval(m);
            let chord = pb.0 - pa.0;
            let off = |p: V3| {
                let l = chord.dot(chord);
                let k = if l > 0.0 {
                    ((p - pa.0).dot(chord) / l).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                p.dist(pa.0 + chord * k)
            };
            let turns = |x: V3, y: V3, limit: f64| match (x.unit(), y.unit()) {
                (Some(x), Some(y)) => x.dot(y) < limit,
                _ => false,
            };
            // Turning in a piece too short to see does not count, so a kink ends.
            let tiny = chord.len() < tol.chord * 0.02 && off(pm.0) < tol.chord * 0.02;
            let coarse = off(pm.0) > tol.chord
                || off(eval(0.5 * (a + m)).0) > tol.chord
                || (!tiny
                    && (turns(pa.1, pb.1, cos)
                        || turns(pa.1, pm.1, half - 1e-9)
                        || turns(pm.1, pb.1, half - 1e-9)));
            if coarse && depth < 16 && out.len() + todo.len() < max {
                todo.push((m, pm, b, pb, depth + 1));
                todo.push((a, pa, m, pm, depth + 1));
            } else {
                out.push(b);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bspline::{Implied, Knots};

    #[test]
    fn nearest_undoes_eval() {
        let f = Frame::new(
            v3(1.0, 2.0, 3.0),
            Some(v3(1.0, 1.0, 1.0)),
            Some(v3(1.0, 0.0, 0.0)),
        );
        let pts: Vec<V3> = (0..9)
            .map(|i| v3(f64::from(i), f64::from(i * i % 7), f64::from(i % 3)))
            .collect();
        let k = Knots::implied(Implied::Clamped, 3, 9).unwrap();
        let curves = [
            Curve::Line {
                o: f.o,
                d: v3(0.0, 2.0, 1.0),
            },
            Curve::Ellipse { f, a: 2.0, b: 2.0 },
            Curve::Ellipse { f, a: 5.0, b: 0.7 },
            Curve::Parabola { f, focal: 1.5 },
            Curve::Hyperbola { f, a: 1.0, b: 2.0 },
            Curve::Spline(Box::new(SplineCurve::new(k, &pts, None).unwrap())),
            Curve::Polyline(pts),
        ];
        for c in &curves {
            for i in 0..=20 {
                let t = f64::from(i) * 0.1 + 0.05;
                let p = c.eval(t).0;
                let back = c.eval(c.nearest(p)).0;
                assert!(back.dist(p) < 1e-7, "{c:?} at {t}: {}", back.dist(p));
            }
        }
    }

    #[test]
    fn pieces_stay_within_the_tolerance() {
        let c = Curve::Ellipse {
            f: Frame::WORLD,
            a: 10.0,
            b: 10.0,
        };
        let tol = Tolerance {
            chord: 0.01,
            angle: 0.5,
        };
        let t = follow(&|t| c.eval(t), &c.breaks(0.0, TAU), tol, 10_000);
        for w in t.windows(2) {
            let m = (c.eval(w[0]).0 + c.eval(w[1]).0) * 0.5;
            assert!(10.0 - m.len() < 0.0101);
        }
        assert!(t.len() < 150);
        assert_eq!(t[t.len() - 1], TAU);
    }
}
