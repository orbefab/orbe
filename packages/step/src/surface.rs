//! Surfaces a face lies on. Every point has a place `(u, v)`, and the outward side is where
//! `du x dv` points.

use crate::bspline::SplineSurface;
use crate::curve::Curve;
use crate::math::{Frame, PI, TAU, V3, sin_cos, v3};

/// A place on a surface.
pub type Uv = [f64; 2];

/// A line of places that is a single point in space, such as a sphere's pole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pole {
    /// The direction that is fixed: 0 for u, 1 for v.
    pub axis: usize,
    /// Its value there.
    pub at: f64,
    pub point: V3,
}

#[derive(Clone, Debug)]
pub enum Shape {
    Plane,
    Cylinder {
        r: f64,
    },
    /// `r` at v = 0, wider by `slope` for each step along the axis.
    Cone {
        r: f64,
        slope: f64,
    },
    Sphere {
        r: f64,
    },
    /// A negative `big` is the inner sheet of a ring that crosses itself, see
    /// [`Surface::sheet`].
    Torus {
        big: f64,
        small: f64,
    },
    Spline(Box<SplineSurface>),
    /// A curve moved along a direction.
    Extrusion {
        c: Curve,
        d: V3,
    },
    /// A curve turned about the frame's z.
    Revolution {
        c: Curve,
    },
    Offset {
        base: Box<Surface>,
        by: f64,
    },
}

#[derive(Clone, Debug)]
pub struct Surface {
    pub f: Frame,
    pub shape: Shape,
    pub period: [Option<f64>; 2],
    /// Where a bounded direction ends.
    pub range: [Option<(f64, f64)>; 2],
    pub poles: Vec<Pole>,
    /// Places spread over a spline, to start a search from.
    seeds: Vec<(Uv, V3)>,
}

impl Surface {
    pub fn new(f: Frame, shape: Shape) -> Surface {
        let mut s = Surface {
            f,
            shape,
            period: [None, None],
            range: [None, None],
            poles: Vec::new(),
            seeds: Vec::new(),
        };
        s.period = match &s.shape {
            Shape::Plane => [None, None],
            Shape::Cylinder { .. } | Shape::Cone { .. } | Shape::Sphere { .. } => [Some(TAU), None],
            Shape::Torus { .. } => [Some(TAU), Some(TAU)],
            Shape::Spline(b) => {
                s.range = [Some(b.u.domain()), Some(b.v.domain())];
                s.spline_closes(b)
            }
            Shape::Extrusion { c, .. } => {
                s.range = [c.domain(), None];
                [c.period(), None]
            }
            Shape::Revolution { c } => {
                s.range = [None, c.domain()];
                [Some(TAU), c.period()]
            }
            Shape::Offset { base, .. } => {
                s.range = base.range;
                base.period
            }
        };
        s.poles = s.find_poles();
        s
    }

    /// One sheet of a ring whose tube is wider than its hole and so crosses itself, from the point
    /// on the axis below to the one above. The inner sheet is the lemon in the middle.
    pub fn sheet(f: Frame, big: f64, small: f64, outer: bool) -> Surface {
        let big = if outer { big } else { -big };
        let mut s = Surface::new(f, Shape::Torus { big, small });
        // The ring is `big + small cos v` wide, and a sheet ends where that is nothing.
        let end = libm::acos((-big / small).clamp(-1.0, 1.0));
        s.period[1] = None;
        s.range[1] = Some((-end, end));
        s.poles = [-end, end]
            .map(|at| Pole {
                axis: 1,
                at,
                point: f.o + f.z * (small * libm::sin(at)),
            })
            .to_vec();
        s
    }

    /// Which directions of a spline come back to where they start.
    fn spline_closes(&self, b: &SplineSurface) -> [Option<f64>; 2] {
        let ends = [b.u.domain(), b.v.domain()];
        let mut size: f64 = 0.0;
        let mut gap = [0.0f64; 2];
        for i in 0..=8 {
            for (axis, gap) in gap.iter_mut().enumerate() {
                let (lo, hi) = ends[1 - axis];
                let t = lo + (hi - lo) * f64::from(i) / 8.0;
                let at = |e: f64| {
                    if axis == 0 {
                        b.eval(e, t).0
                    } else {
                        b.eval(t, e).0
                    }
                };
                let (a, z) = (at(ends[axis].0), at(ends[axis].1));
                let mid = at(0.5 * (ends[axis].0 + ends[axis].1));
                *gap = gap.max(a.dist(z));
                size = size.max(a.dist(mid));
            }
        }
        let close = |axis: usize| {
            let (lo, hi) = ends[axis];
            (gap[axis] < 1e-5 * size.max(1e-3)).then_some(hi - lo)
        };
        [close(0), close(1)]
    }

    fn find_poles(&self) -> Vec<Pole> {
        let pole = |axis, at, point| Pole { axis, at, point };
        match &self.shape {
            Shape::Cone { r, slope } if *slope != 0.0 => {
                let v = -r / slope;
                vec![pole(1, v, self.f.o + self.f.z * v)]
            }
            Shape::Sphere { r } => vec![
                pole(1, -PI / 2.0, self.f.o - self.f.z * *r),
                pole(1, PI / 2.0, self.f.o + self.f.z * *r),
            ],
            Shape::Spline(_) | Shape::Offset { .. } => {
                let mut out = Vec::new();
                for axis in 0..2 {
                    if self.period[axis].is_some() {
                        continue;
                    }
                    let (Some((lo, hi)), Some((a, b))) = (self.range[axis], self.range[1 - axis])
                    else {
                        continue;
                    };
                    for at in [lo, hi] {
                        let p = |t: f64| {
                            if axis == 0 {
                                self.eval(at, t).0
                            } else {
                                self.eval(t, at).0
                            }
                        };
                        let first = p(a);
                        if (1..=8).all(|i| p(a + (b - a) * f64::from(i) / 8.0).dist(first) < 1e-5) {
                            out.push(pole(axis, at, first));
                        }
                    }
                }
                out
            }
            Shape::Revolution { c } => {
                let Some((lo, hi)) = c.domain() else {
                    return Vec::new();
                };
                let off = |v: f64| {
                    let l = self.f.local(c.eval(v).0);
                    libm::hypot(l.x, l.y)
                };
                [lo, hi]
                    .into_iter()
                    .filter(|v| off(*v) < 1e-6)
                    .map(|v| pole(1, v, c.eval(v).0))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Where a circle in a plane through the axis comes to `ring` from the axis at height `z`.
    /// It may cross the axis, so both sides are tried.
    fn on_turned_circle(&self, c: &Curve, ring: f64, z: f64, near: Option<f64>) -> Option<f64> {
        let Curve::Ellipse { f, a, b } = c else {
            return None;
        };
        let level = f.z.dot(self.f.z).abs() < 1e-9;
        if (a - b).abs() > 1e-9 * a || !level || (f.o - self.f.o).dot(f.z).abs() > 1e-7 {
            return None;
        }
        let out = self.f.z.cross(f.z);
        let side = |ring: f64| {
            let p = self.f.o + out * ring + self.f.z * z - f.o;
            let v = libm::atan2(p.dot(f.y), p.dot(f.x));
            ((p.len() - a).abs(), v)
        };
        let far = |v: f64| near.map_or(0.0, |n| (v - n - ((v - n) / TAU).round() * TAU).abs());
        let (p, q) = (side(ring), side(-ring));
        // A point may be on both sides, and then the one nearby is meant.
        let first = if p.0.max(q.0) < 1e-6 {
            far(p.1) <= far(q.1)
        } else {
            p.0 <= q.0
        };
        Some(if first { p.1 } else { q.1 })
    }

    /// The point at a place and its slopes along u and v.
    pub fn eval(&self, u: f64, v: f64) -> (V3, V3, V3) {
        let f = &self.f;
        match &self.shape {
            Shape::Plane => (f.point(v3(u, v, 0.0)), f.x, f.y),
            Shape::Cylinder { r } => {
                let (s, c) = sin_cos(u);
                (
                    f.point(v3(r * c, r * s, v)),
                    f.dir(v3(-r * s, r * c, 0.0)),
                    f.z,
                )
            }
            Shape::Cone { r, slope } => {
                let (s, c) = sin_cos(u);
                let r = r + v * slope;
                (
                    f.point(v3(r * c, r * s, v)),
                    f.dir(v3(-r * s, r * c, 0.0)),
                    f.dir(v3(slope * c, slope * s, 1.0)),
                )
            }
            Shape::Sphere { r } => {
                let (s, c) = sin_cos(u);
                let (sv, cv) = sin_cos(v);
                (
                    f.point(v3(r * cv * c, r * cv * s, r * sv)),
                    f.dir(v3(-r * cv * s, r * cv * c, 0.0)),
                    f.dir(v3(-r * sv * c, -r * sv * s, r * cv)),
                )
            }
            Shape::Torus { big, small } => {
                let (s, c) = sin_cos(u);
                let (sv, cv) = sin_cos(v);
                let r = big + small * cv;
                (
                    f.point(v3(r * c, r * s, small * sv)),
                    f.dir(v3(-r * s, r * c, 0.0)),
                    f.dir(v3(-small * sv * c, -small * sv * s, small * cv)),
                )
            }
            Shape::Spline(b) => {
                let [u, v] = self.inside([u, v]);
                b.eval(u, v)
            }
            Shape::Extrusion { c, d } => {
                let (p, t) = c.eval(u);
                (p + *d * v, t, *d)
            }
            Shape::Revolution { c } => {
                let (p, t) = c.eval(v);
                let (s, k) = sin_cos(u);
                let turn = |q: V3| v3(q.x * k - q.y * s, q.x * s + q.y * k, q.z);
                let l = turn(f.local(p));
                let t = turn(v3(t.dot(f.x), t.dot(f.y), t.dot(f.z)));
                (f.point(l), f.dir(v3(-l.y, l.x, 0.0)), f.dir(t))
            }
            Shape::Offset { base, by } => {
                let at = |u: f64, v: f64| {
                    let (p, su, sv) = base.eval(u, v);
                    p + su.cross(sv).unit().unwrap_or_default() * *by
                };
                let (_, su, sv) = base.eval(u, v);
                // Slopes by small steps, since a spline's second slopes are not kept.
                let h = |axis: usize, s: V3| {
                    let span = self.range[axis].map_or(1.0, |(a, b)| b - a);
                    (1e-5 * span).min(1e-3 / s.len().max(1e-9))
                };
                let (hu, hv) = (h(0, su), h(1, sv));
                (
                    at(u, v),
                    (at(u + hu, v) - at(u - hu, v)) * (0.5 / hu),
                    (at(u, v + hv) - at(u, v - hv)) * (0.5 / hv),
                )
            }
        }
    }

    /// The outward direction, or nothing at a pole.
    pub fn normal(&self, at: Uv) -> Option<V3> {
        let (_, su, sv) = self.eval(at[0], at[1]);
        let n = su.cross(sv);
        (n.len() > 1e-9 * su.len() * sv.len()).then_some(n)?.unit()
    }

    /// Brings a place into the range, round the way a closed direction goes.
    fn inside(&self, mut at: Uv) -> Uv {
        for (t, (range, period)) in at.iter_mut().zip(self.range.iter().zip(self.period)) {
            if let Some((a, b)) = *range
                && !(a..=b).contains(t)
            {
                *t = match period {
                    Some(p) => a + (*t - a).rem_euclid(p),
                    None => t.clamp(a, b),
                };
            }
        }
        at
    }

    /// Prepares a spline for [`Surface::place`]. Other surfaces need nothing.
    pub fn prepare(&mut self) {
        if let Shape::Offset { base, .. } = &mut self.shape {
            base.prepare();
            return;
        }
        let Shape::Spline(b) = &self.shape else {
            return;
        };
        let lines = |k: &crate::bspline::Knots| {
            let breaks = k.breaks();
            let n = (60 / breaks.len()).clamp(1, k.degree + 1);
            let mut out = Vec::new();
            for w in breaks.windows(2) {
                out.extend((0..n).map(|i| w[0] + (w[1] - w[0]) * i as f64 / n as f64));
            }
            out.push(breaks[breaks.len() - 1]);
            // A spline of thousands of pieces keeps the search short.
            let skip = out.len().div_ceil(120);
            out.into_iter().step_by(skip).collect::<Vec<f64>>()
        };
        let (us, vs) = (lines(&b.u), lines(&b.v));
        let mut seeds = Vec::with_capacity(us.len() * vs.len());
        for u in &us {
            for v in &vs {
                seeds.push(([*u, *v], b.eval(*u, *v).0));
            }
        }
        self.seeds = seeds;
    }

    /// The place of a point on or near the surface. `near` is the place of a point close by, and
    /// decides between places that fit alike.
    pub fn place(&self, p: V3, near: Option<Uv>) -> Uv {
        let l = self.f.local(p);
        let turn = || libm::atan2(l.y, l.x);
        match &self.shape {
            Shape::Plane => [l.x, l.y],
            Shape::Cylinder { .. } => [turn(), l.z],
            Shape::Cone { r, slope } => {
                // The nearest point along the slope, seen in the plane through the axis.
                let off = libm::hypot(l.x, l.y) - r;
                [turn(), (l.z + off * slope) / (1.0 + slope * slope)]
            }
            Shape::Sphere { .. } => [turn(), libm::atan2(l.z, libm::hypot(l.x, l.y))],
            Shape::Torus { big, small } => {
                let ring = libm::hypot(l.x, l.y);
                let v = libm::atan2(l.z, ring - big);
                // A torus that crosses itself has a second place on its inner sheet.
                if self.period[1].is_some()
                    && small > big
                    && let Some(near) = near
                {
                    let inner = libm::atan2(l.z, -ring - big);
                    let far = |v: f64| (v - near[1] - ((v - near[1]) / TAU).round() * TAU).abs();
                    if far(inner) < far(v) {
                        return [turn() + PI, inner];
                    }
                }
                [turn(), v]
            }
            Shape::Extrusion { c, d } => {
                // Along the direction the point may be anywhere, so search in its shadow.
                let dd = d.dot(*d);
                let shadow = |q: V3| q - *d * (q.dot(*d) / dd);
                let u = search(c, near.map(|n| n[0]), &|q| shadow(q - p).len());
                [u, (p - c.eval(u).0).dot(*d) / dd]
            }
            Shape::Revolution { c } => {
                let ring = |q: V3| (libm::hypot(q.x, q.y), q.z);
                let (pr, pz) = ring(l);
                let near_v = near.map(|n| n[1]);
                let v = self.on_turned_circle(c, pr, pz, near_v).unwrap_or_else(|| {
                    search(c, near_v, &|q| {
                        let (r, z) = ring(self.f.local(q));
                        libm::hypot(r - pr, z - pz)
                    })
                });
                let q = self.f.local(c.eval(v).0);
                [turn() - libm::atan2(q.y, q.x), v]
            }
            Shape::Offset { base, .. } => base.place(p, near),
            Shape::Spline(_) => self.spline_place(p, near),
        }
    }

    fn spline_place(&self, p: V3, near: Option<Uv>) -> Uv {
        let mut best = (f64::INFINITY, [0.0, 0.0]);
        if let Some(n) = near {
            let at = self.newton(p, self.inside(n));
            best = (self.eval(at[0], at[1]).0.dist(p), at);
            if best.0 < 1e-5 {
                return best.1;
            }
        }
        // The nearest seeds, each at a point of its own. Around a pole many share one.
        let mut starts: Vec<(f64, Uv, V3)> = Vec::new();
        const STARTS: usize = 12;
        for (at, q) in &self.seeds {
            let d = q.dist(p);
            if starts.len() < STARTS || d < starts[STARTS - 1].0 {
                if starts.iter().any(|s| s.2.dist(*q) < 1e-7) {
                    continue;
                }
                let i = starts.partition_point(|s| s.0 <= d);
                starts.insert(i, (d, *at, *q));
                starts.truncate(STARTS);
            }
        }
        for (i, (_, at, _)) in starts.into_iter().enumerate() {
            // The far seeds help only where the near ones all fail.
            if i >= 5 && best.0 < 1e-2 {
                break;
            }
            let at = self.newton(p, at);
            let d = self.eval(at[0], at[1]).0.dist(p);
            if d < best.0 - 1e-9 {
                best = (d, at);
            }
            if best.0 < 1e-6 {
                break;
            }
        }
        best.1
    }

    /// Walks to the nearest place close by. A step that does not help is halved.
    fn newton(&self, p: V3, mut at: Uv) -> Uv {
        let (mut q, mut su, mut sv) = self.eval(at[0], at[1]);
        for _ in 0..40 {
            let d = p - q;
            let off = d.len();
            if off < 1e-10 {
                break;
            }
            let (a, b, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
            let (e, g) = (su.dot(d), sv.dot(d));
            let det = a * c - b * b;
            let mut step = if det > 1e-12 * a * c && det > 0.0 {
                [(e * c - g * b) / det, (g * a - e * b) / det]
            } else {
                // The two slopes run alike, so follow the longer one.
                [
                    if a >= c && a > 0.0 { e / a } else { 0.0 },
                    if c > a { g / c } else { 0.0 },
                ]
            };
            // At an open end only the step along it can help.
            for i in 0..2 {
                if self.period[i].is_none()
                    && let Some((lo, hi)) = self.range[i]
                    && ((at[i] <= lo && step[i] < 0.0) || (at[i] >= hi && step[i] > 0.0))
                {
                    let (s, l, h) = [(sv, c, g), (su, a, e)][i];
                    step = [0.0; 2];
                    if s.dot(s) > 0.0 {
                        step[1 - i] = h / l;
                    }
                }
            }
            let mut moved = false;
            for _ in 0..12 {
                let next = self.inside([at[0] + step[0], at[1] + step[1]]);
                let e = self.eval(next[0], next[1]);
                if e.0.dist(p) < off {
                    let far = self
                        .range
                        .iter()
                        .zip(at.iter().zip(next))
                        .any(|(r, (a, b))| {
                            (a - b).abs() > 1e-13 * r.map_or(1.0, |(lo, hi)| hi - lo)
                        });
                    moved = far;
                    at = next;
                    (q, su, sv) = e;
                    break;
                }
                step = [step[0] * 0.5, step[1] * 0.5];
            }
            if !moved {
                break;
            }
        }
        at
    }

    /// Values along one direction between which the surface may bend another way.
    pub fn breaks(&self, axis: usize, from: f64, to: f64) -> Vec<f64> {
        let spread = |n: usize| -> Vec<f64> {
            (0..=n)
                .map(|i| from + (to - from) * i as f64 / n as f64)
                .collect()
        };
        match (&self.shape, axis) {
            (Shape::Extrusion { c, .. }, 0) | (Shape::Revolution { c }, 1) => c.breaks(from, to),
            (Shape::Spline(b), _) => {
                let k = if axis == 0 { &b.u } else { &b.v };
                let knots = k.breaks();
                let span = knots[knots.len() - 1] - knots[0];
                let gap = (to - from) * 1e-6;
                let mut out = vec![from];
                for turn in [-1.0, 0.0, 1.0] {
                    for k in &knots {
                        let k = k + turn * span;
                        if k > out[out.len() - 1] + gap && k < to - gap {
                            out.push(k);
                        }
                    }
                }
                out.push(to);
                // One piece can bend twice, so its middle counts too.
                if out.len() < 4 && k.degree > 1 {
                    let mid: Vec<f64> = out.windows(2).map(|w| 0.5 * (w[0] + w[1])).collect();
                    out.extend(mid);
                    out.sort_by(f64::total_cmp);
                }
                out
            }
            (Shape::Offset { base, .. }, _) => base.breaks(axis, from, to),
            _ => match self.period[axis] {
                Some(p) => {
                    spread(((to - from) / (p / 8.0) - 1e-9).ceil().clamp(1.0, 64.0) as usize)
                }
                None => spread(1),
            },
        }
    }

    /// Whether every line along this direction is straight.
    pub fn straight(&self, axis: usize) -> bool {
        match &self.shape {
            Shape::Plane => true,
            Shape::Cylinder { .. } | Shape::Cone { .. } | Shape::Extrusion { .. } => axis == 1,
            Shape::Spline(b) => {
                // Straight along one direction and turning along the other still twists, which
                // the refinement of the triangles sees to.
                let k = if axis == 0 { &b.u } else { &b.v };
                k.degree == 1 && k.breaks().len() == 2
            }
            _ => false,
        }
    }
}

/// The curve's value where `off` is least. A value found near `near` wins when it fits.
fn search(c: &Curve, near: Option<f64>, off: &dyn Fn(V3) -> f64) -> f64 {
    let (lo, hi) = c.domain().unwrap_or((-1e4, 1e4));
    let period = c.period();
    let fold = |t: f64| match period {
        Some(p) => lo + (t - lo).rem_euclid(p),
        None => t.clamp(lo, hi),
    };
    // The least value between two bounds, by golden sections and then small steps.
    let refine = |mut a: f64, mut b: f64| {
        const G: f64 = 0.618_033_988_749_894_9;
        let mut x = b - (b - a) * G;
        let mut y = a + (b - a) * G;
        let (mut fx, mut fy) = (off(c.eval(fold(x)).0), off(c.eval(fold(y)).0));
        for _ in 0..70 {
            if fx < fy {
                (b, y, fy) = (y, x, fx);
                x = b - (b - a) * G;
                fx = off(c.eval(fold(x)).0);
            } else {
                (a, x, fx) = (x, y, fy);
                y = a + (b - a) * G;
                fy = off(c.eval(fold(y)).0);
            }
        }
        let mut best = (fx, x);
        for t in [a, b, y] {
            let d = off(c.eval(fold(t)).0);
            if d < best.0 {
                best = (d, t);
            }
        }
        (best.0, fold(best.1))
    };
    let breaks = c.breaks(lo, hi);
    let n = (64 / breaks.len()).clamp(3, 16);
    let mut grid = Vec::new();
    for w in breaks.windows(2) {
        grid.extend((0..n).map(|i| w[0] + (w[1] - w[0]) * i as f64 / n as f64));
    }
    grid.push(hi);
    let at: Vec<f64> = grid.iter().map(|t| off(c.eval(*t).0)).collect();
    let last = grid.len() - 1;
    let step = (hi - lo) / last as f64;
    if let Some(t) = near {
        let t = fold(t);
        let (lo, hi) = match period {
            Some(_) => (t - 2.0 * step, t + 2.0 * step),
            None => ((t - 2.0 * step).max(lo), (t + 2.0 * step).min(hi)),
        };
        let found = refine(lo, hi);
        if found.0 < 1e-6 {
            return found.1;
        }
    }
    let mut starts: Vec<(f64, usize)> = (0..=last)
        .filter(|i| (*i == 0 || at[*i] <= at[i - 1]) && (*i == last || at[*i] <= at[i + 1]))
        .map(|i| (at[i], i))
        .collect();
    starts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best = (f64::INFINITY, lo);
    for (_, i) in starts.into_iter().take(5) {
        let found = refine(grid[i.saturating_sub(1)], grid[(i + 1).min(last)]);
        if found.0 < best.0 - 1e-9 {
            best = found;
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bspline::{Implied, Knots, SplineCurve};

    fn frame() -> Frame {
        Frame::new(
            v3(1.0, -2.0, 0.5),
            Some(v3(0.3, 1.0, 0.2)),
            Some(v3(1.0, 0.0, 0.0)),
        )
    }

    fn all() -> Vec<Surface> {
        let f = frame();
        let bump = |i: usize| v3((i / 5) as f64, (i % 5) as f64, ((i * 7) % 5) as f64 * 0.3);
        let pts: Vec<V3> = (0..25).map(bump).collect();
        let k = || Knots::implied(Implied::Clamped, 3, 5).unwrap();
        let spline = SplineSurface::new(k(), k(), &pts, None).unwrap();
        let line: Vec<V3> = (0..5)
            .map(|i| f.point(v3(3.0 + (i % 2) as f64, 0.3, i as f64)))
            .collect();
        let c = Curve::Spline(Box::new(SplineCurve::new(k(), &line, None).unwrap()));
        let shapes = [
            Shape::Plane,
            Shape::Cylinder { r: 2.0 },
            Shape::Cone {
                r: 5.0,
                slope: -0.4,
            },
            Shape::Sphere { r: 3.0 },
            Shape::Torus {
                big: 4.0,
                small: 1.0,
            },
            Shape::Spline(Box::new(spline.clone())),
            Shape::Extrusion {
                c: c.clone(),
                d: v3(0.0, 1.0, 1.0),
            },
            Shape::Revolution { c },
            Shape::Offset {
                base: Box::new(Surface::new(f, Shape::Spline(Box::new(spline)))),
                by: 0.05,
            },
        ];
        let mut out: Vec<Surface> = shapes.into_iter().map(|s| Surface::new(f, s)).collect();
        out.push(Surface::sheet(f, 1.0, 6.0, true));
        out.push(Surface::sheet(f, 0.5, 6.0, false));
        out.iter_mut().for_each(Surface::prepare);
        out
    }

    #[test]
    fn place_undoes_eval() {
        for s in all() {
            for (u, v) in [(0.2, 0.3), (1.1, 1.3), (1.9, 0.1), (0.7, 1.45)] {
                let p = s.eval(u, v).0;
                let [a, b] = s.place(p, None);
                let back = s.eval(a, b).0;
                assert!(back.dist(p) < 1e-5, "{:?}: {}", s.shape, back.dist(p));
            }
        }
    }

    #[test]
    fn a_wide_arc_across_the_axis_is_placed_on_its_own_side() {
        // The arc runs almost level through the axis, 3 mm of a circle 235 mm wide.
        let arc = Frame::new(v3(-26.0, 0.0, 233.0), Some(v3(0.0, 1.0, 0.0)), None);
        let c = Curve::Ellipse {
            f: arc,
            a: 235.0,
            b: 235.0,
        };
        let s = Surface::new(Frame::WORLD, Shape::Revolution { c });
        let foot = |ring: f64| {
            let p = v3(
                ring,
                0.0,
                233.0 - libm::sqrt(235.0 * 235.0 - (ring + 26.0) * (ring + 26.0)),
            );
            let d = p - arc.o;
            libm::atan2(d.dot(arc.y), d.dot(arc.x))
        };
        for ring in [3.5, 2.0, 0.5, -0.5, -3.5] {
            let at = [0.4, foot(ring)];
            let back = s.place(s.eval(at[0], at[1]).0, None);
            let off = [0, 1].map(|i| (back[i] - at[i]).rem_euclid(TAU));
            assert!(off.iter().all(|d| d.min(TAU - d) < 1e-9), "{ring}: {off:?}");
        }
    }

    #[test]
    fn slopes_match_small_steps() {
        for s in all() {
            let (u, v, h) = (0.6, 0.7, 1e-6);
            let (_, su, sv) = s.eval(u, v);
            let du = (s.eval(u + h, v).0 - s.eval(u - h, v).0) * (0.5 / h);
            let dv = (s.eval(u, v + h).0 - s.eval(u, v - h).0) * (0.5 / h);
            assert!(su.dist(du) < 1e-4 && sv.dist(dv) < 1e-4, "{:?}", s.shape);
        }
    }

    #[test]
    fn poles_are_found() {
        let s = Surface::new(
            frame(),
            Shape::Cone {
                r: 5.0,
                slope: -0.5,
            },
        );
        assert_eq!(s.poles.len(), 1);
        assert!((s.poles[0].at - 10.0).abs() < 1e-12);
        assert!(s.eval(1.0, 10.0).0.dist(s.poles[0].point) < 1e-12);
    }
}
