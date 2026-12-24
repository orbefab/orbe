//! Turns one trimmed face into triangles. The border runs through the points its edges share
//! with the faces next door, so faces meet without gaps.

use std::collections::BTreeMap;

use crate::cdt::{CORNERS, Cdt, P2, Spot, Stop, side};
use crate::curve::{Tolerance, follow};
use crate::math::{Frame, V3, v3};
use crate::surface::{Shape, Surface, Uv};

/// A border piece no edge of the file stands behind.
pub const NO_EDGE: u32 = u32::MAX;

/// A point of a border loop and the edge that leaves it.
#[derive(Clone, Copy, Debug)]
pub struct LoopPoint {
    pub point: u32,
    pub edge: u32,
}

/// The triangles of one face.
#[derive(Clone, Debug, Default)]
pub struct FaceMesh {
    /// Points of the body, by number.
    pub points: Vec<u32>,
    pub normals: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

/// Why a face has no triangles.
#[derive(Clone, Debug, PartialEq)]
pub enum FaceError {
    /// Borders cross where these edges run, so they need more points.
    Crossing(Vec<u32>),
    /// Nothing can be drawn, with the reason.
    Shape(&'static str),
}

#[derive(Clone, Copy, Debug)]
struct Corner {
    uv: Uv,
    point: u32,
    edge: u32,
}

/// A border loop laid out flat, with how often it goes round each closed direction.
#[derive(Clone, Debug)]
struct Flat {
    c: Vec<Corner>,
    turns: [i32; 2],
}

impl Flat {
    fn shift(&mut self, by: Uv) {
        for c in &mut self.c {
            c.uv = [c.uv[0] + by[0], c.uv[1] + by[1]];
        }
    }

    fn mean(&self, axis: usize) -> f64 {
        self.c.iter().map(|c| c.uv[axis]).sum::<f64>() / self.c.len() as f64
    }

    /// The loop from corner `i` on, ending with the same corner one turn further.
    fn unrolled(&self, i: usize, turn: Uv) -> Vec<Corner> {
        let n = self.c.len();
        (0..=n)
            .map(|k| {
                let mut c = self.c[(i + k) % n];
                if i + k >= n {
                    c.uv = [c.uv[0] + turn[0], c.uv[1] + turn[1]];
                }
                c
            })
            .collect()
    }
}

fn area(c: &[Corner]) -> f64 {
    let o = c[0].uv;
    let mut sum = 0.0;
    for i in 1..c.len() - 1 {
        let (a, b) = (c[i].uv, c[i + 1].uv);
        sum += (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    }
    0.5 * sum
}

/// Whether a ring runs out and almost the same way back.
fn is_sliver(c: &[Corner]) -> bool {
    let round: f64 = (0..c.len())
        .map(|i| {
            let (a, b) = (c[i].uv, c[(i + 1) % c.len()].uv);
            libm::hypot(b[0] - a[0], b[1] - a[1])
        })
        .sum();
    area(c).abs() < 1e-4 * round * round
}

/// Runs a ring the other way. Each corner takes the edge that now leaves it.
fn turn_back(c: &mut [Corner]) {
    let edges: Vec<u32> = c.iter().map(|c| c.edge).collect();
    let n = c.len();
    c.reverse();
    for (i, c) in c.iter_mut().enumerate() {
        c.edge = edges[(2 * n - 2 - i) % n];
    }
}

fn holds(c: &[Corner], p: Uv) -> bool {
    let mut yes = false;
    for i in 0..c.len() {
        let (a, b) = (c[i].uv, c[(i + 1) % c.len()].uv);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            yes = !yes;
        }
    }
    yes
}

/// Meshes one face. `reversed` says its outward side is against the surface's own. New points
/// are added to `points`. With `force`, borders that still cross are joined where they do.
pub fn mesh(
    surface: &Surface,
    loops: &[Vec<LoopPoint>],
    reversed: bool,
    points: &mut Vec<V3>,
    tol: Tolerance,
    force: bool,
) -> Result<FaceMesh, FaceError> {
    let mut own;
    let mut s = surface;
    if let Shape::Sphere { .. } = s.shape
        && let Some(f) = quiet_axis(s, loops, points)
    {
        own = s.clone();
        own.f = f;
        own = Surface::new(own.f, own.shape);
        s = &own;
    }
    let first = points.len();
    let mut m = Mesher {
        first,
        s,
        points,
        tol,
        rings: Vec::new(),
        pole_eps: 1e-4,
    };
    let mut flats = Vec::new();
    for l in loops {
        let mut l: Vec<LoopPoint> = l.clone();
        l.dedup_by(|b, a| {
            b.point == a.point && {
                a.edge = b.edge;
                true
            }
        });
        while l.len() > 1 && l[0].point == l[l.len() - 1].point {
            l.pop();
        }
        if l.len() < 2 {
            continue;
        }
        if reversed {
            // Each point takes the edge that now leaves it.
            let n = l.len();
            l = (0..n)
                .map(|i| LoopPoint {
                    point: l[n - 1 - i].point,
                    edge: l[(2 * n - 2 - i) % n].edge,
                })
                .collect();
        }
        // Round a pole the file's way decides, and a loop that then does not close has it wrong.
        let f = m.lay_flat(&l, false);
        let again = match &f {
            Some(f) if f.turns != [0, 0] && !s.poles.is_empty() => {
                m.lay_flat(&l, true).filter(|f| f.turns == [0, 0])
            }
            _ => None,
        };
        flats.extend(again.or(f));
    }
    m.join(flats)?;
    m.fill(reversed, force)
}

/// A frame for a sphere whose poles are far from the border. Nothing when the border already
/// runs along the sphere's own seam.
fn quiet_axis(s: &Surface, loops: &[Vec<LoopPoint>], points: &[V3]) -> Option<Frame> {
    let mut seen = BTreeMap::new();
    let mut dirs = Vec::new();
    for l in loops {
        for (i, a) in l.iter().enumerate() {
            let b = l[(i + 1) % l.len()];
            let key = (a.point.min(b.point), a.point.max(b.point));
            let n = seen.entry(key).or_insert(0);
            *n += 1;
            if *n > 1 && l.len() > 2 {
                return None;
            }
            dirs.extend((points[a.point as usize] - s.f.o).unit());
        }
    }
    if dirs.is_empty() {
        return None;
    }
    let mut best = (0.0, s.f.z);
    for (x, y, z) in [
        (0.0, 0.0, 1.0),
        (0.0, 1.0, 0.0),
        (1.0, 0.0, 0.0),
        (1.0, 1.0, 0.0),
        (1.0, -1.0, 0.0),
        (0.0, 1.0, 1.0),
        (0.0, 1.0, -1.0),
        (1.0, 0.0, 1.0),
        (1.0, 0.0, -1.0),
        (1.0, 1.0, 1.0),
        (1.0, 1.0, -1.0),
        (1.0, -1.0, 1.0),
        (-1.0, 1.0, 1.0),
    ] {
        let z = s.f.dir(v3(x, y, z)).unit()?;
        let near = dirs.iter().map(|d| d.dot(z).abs()).fold(0.0, f64::max);
        // The first axis wins unless another is clearly better.
        if 1.0 - near > best.0 * 1.2 + 1e-6 {
            best = (1.0 - near, z);
        }
    }
    Some(Frame::new(s.f.o, Some(best.1), Some(s.f.x)))
}

struct Mesher<'a> {
    s: &'a Surface,
    points: &'a mut Vec<V3>,
    tol: Tolerance,
    rings: Vec<Vec<Corner>>,
    pole_eps: f64,
    /// Where the points this face adds begin.
    first: usize,
}

impl Mesher<'_> {
    fn add(&mut self, p: V3) -> u32 {
        self.points.push(p);
        self.points.len() as u32 - 1
    }

    /// Lays a loop out on the plane of places, the inside on its left, or on its right when it is
    /// `mirrored`.
    fn lay_flat(&mut self, l: &[LoopPoint], mirrored: bool) -> Option<Flat> {
        let n = l.len();
        let pole_of = |p: V3| {
            self.s
                .poles
                .iter()
                .find(|q| q.point.dist(p) < self.pole_eps)
                .copied()
        };
        let at = |i: usize| self.points[l[i % n].point as usize];
        let first = (0..n).find(|i| pole_of(at(*i)).is_none())?;
        // The mean of each direction, to tell which side of the loop a pole is on.
        let mut out: Vec<Corner> = Vec::with_capacity(n + 4);
        let mut last: Option<Uv> = None;
        let mut pending: Option<(crate::surface::Pole, LoopPoint)> = None;
        for k in 0..=n {
            let lp = l[(first + k) % n];
            let p = at(first + k);
            if let Some(pole) = pole_of(p) {
                pending = Some((pole, lp));
                continue;
            }
            let mut uv = self.s.place(p, last);
            if let Some(prev) = last {
                let mut turned = [false; 2];
                if let Some((pole, plp)) = pending.take() {
                    let free = 1 - pole.axis;
                    // The border runs along the pole, from where it came in to where it leaves.
                    let mut a = prev;
                    a[pole.axis] = pole.at;
                    let mut b = a;
                    b[free] = uv[free];
                    if let Some(period) = self.s.period[free] {
                        let above = pole.at > prev[pole.axis];
                        let up = above ^ (pole.axis == 1) ^ mirrored;
                        let sign = if up { 1.0 } else { -1.0 };
                        let mut d = (sign * (uv[free] - prev[free])).rem_euclid(period);
                        if d < 1e-6 * period {
                            d = period;
                        }
                        b[free] = prev[free] + sign * d;
                        uv[free] = b[free];
                        turned[free] = true;
                    }
                    out.push(Corner {
                        uv: a,
                        point: plp.point,
                        edge: NO_EDGE,
                    });
                    out.push(Corner {
                        uv: b,
                        point: plp.point,
                        edge: plp.edge,
                    });
                }
                for axis in 0..2 {
                    if let Some(period) = self.s.period[axis]
                        && !turned[axis]
                    {
                        uv[axis] -= ((uv[axis] - prev[axis]) / period).round() * period;
                    }
                }
            }
            last = Some(uv);
            if k < n {
                out.push(Corner {
                    uv,
                    point: lp.point,
                    edge: lp.edge,
                });
            }
        }
        let (start, end) = (out[0].uv, last?);
        let turns = [0, 1]
            .map(|a| self.s.period[a].map_or(0, |p| ((end[a] - start[a]) / p).round() as i32));
        Some(Flat { c: out, turns })
    }

    fn turn(&self, turns: [i32; 2]) -> Uv {
        [0, 1].map(|a| self.s.period[a].unwrap_or(0.0) * f64::from(turns[a]))
    }

    /// Joins the loops into closed rings around the face.
    fn join(&mut self, flats: Vec<Flat>) -> Result<(), FaceError> {
        let any = !flats.is_empty();
        let (round, flat): (Vec<Flat>, Vec<Flat>) =
            flats.into_iter().partition(|f| f.turns != [0, 0]);
        let mut flat: Vec<Flat> = flat.into_iter().filter(|f| f.c.len() > 2).collect();
        // A border that only runs there and back encloses nothing.
        if round.is_empty() && flat.is_empty() && any {
            return Ok(());
        }
        let outer = if round.is_empty() {
            let outer =
                (0..flat.len()).max_by(|a, b| area(&flat[*a].c).total_cmp(&area(&flat[*b].c)));
            match outer {
                Some(i)
                    if area(&flat[i].c) > 0.0
                        || !self.is_whole()
                        || flat.iter().any(|f| self.goes_round(f)) =>
                {
                    let big = (0..flat.len())
                        .max_by(|a, b| {
                            let size = |i: usize| area(&flat[i].c).abs();
                            size(*a).total_cmp(&size(*b))
                        })
                        .unwrap_or(i);
                    flat.swap_remove(big).c
                }
                _ if self.is_whole() => self.whole(&mut flat)?,
                _ => return Err(FaceError::Shape("it has no border")),
            }
        } else {
            self.band(round, &flat)?
        };
        // Each hole goes to the turn on which it lies inside.
        for f in &mut flat {
            if holds(&outer, f.c[0].uv) || holds(&outer, f.c[f.c.len() / 2].uv) {
                continue;
            }
            let tries = |a: usize| {
                let n = if self.s.period[a].is_some() { 2 } else { 0 };
                (-n..=n).map(move |k| k as f64)
            };
            let p = self.s.period.map(|p| p.unwrap_or(0.0));
            let shift = tries(0)
                .flat_map(|i| tries(1).map(move |j| [i * p[0], j * p[1]]))
                .find(|d| {
                    let q = f.c[0].uv;
                    holds(&outer, [q[0] + d[0], q[1] + d[1]])
                });
            if let Some(d) = shift {
                f.shift(d);
            }
        }
        // The face lies left of its outer border and left of each hole, whatever the file says.
        let mut outer = outer;
        // A sliver's area is too small to tell, and there the way of its edges counts.
        if area(&outer) < 0.0 && !is_sliver(&outer) {
            turn_back(&mut outer);
        }
        let islands: Vec<bool> = flat
            .iter()
            .map(|f| {
                flat.iter()
                    .any(|h| area(&h.c) < 0.0 && holds(&h.c, f.c[0].uv))
            })
            .collect();
        for (f, island) in flat.iter_mut().zip(islands) {
            if area(&f.c) > 0.0 && !island && !is_sliver(&f.c) {
                turn_back(&mut f.c);
            }
        }
        self.rings.push(outer);
        self.rings.extend(flat.into_iter().map(|f| f.c));
        Ok(())
    }

    /// Whether a loop reaches all the way round a closed direction, so it can be no hole.
    fn goes_round(&self, f: &Flat) -> bool {
        (0..2).any(|a| {
            self.s.period[a].is_some_and(|p| {
                let all = || f.c.iter().map(|c| c.uv[a]);
                let least = all().fold(f64::INFINITY, f64::min);
                all().fold(f64::NEG_INFINITY, f64::max) - least > p * (1.0 - 1e-6)
            })
        })
    }

    /// Whether the surface closes on itself all round, such as a sphere.
    fn is_whole(&self) -> bool {
        (0..2).all(|a| {
            self.s.period[a].is_some() || self.s.poles.iter().filter(|p| p.axis == a).count() == 2
        })
    }

    /// Points between two places, both left out, so that straight pieces follow the surface.
    fn cut(&mut self, a: Uv, b: Uv) -> Vec<Corner> {
        let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        let mut breaks = vec![0.0, 1.0];
        for axis in 0..2 {
            let d = b[axis] - a[axis];
            if d.abs() > 1e-12 {
                let (lo, hi) = (a[axis].min(b[axis]), a[axis].max(b[axis]));
                for k in self.s.breaks(axis, lo, hi) {
                    breaks.push(((k - a[axis]) / d).clamp(0.0, 1.0));
                }
            }
        }
        breaks.sort_by(f64::total_cmp);
        breaks.dedup_by(|b, a| *b - *a < 1e-6);
        let d = [b[0] - a[0], b[1] - a[1]];
        let eval = |t: f64| {
            let q = at(t);
            let (p, su, sv) = self.s.eval(q[0], q[1]);
            (p, su * d[0] + sv * d[1])
        };
        let t = follow(&eval, &breaks, self.tol, 2000);
        let inner = &t[1..t.len() - 1];
        inner
            .iter()
            .map(|t| {
                let uv = at(*t);
                let p = self.s.eval(uv[0], uv[1]).0;
                Corner {
                    uv,
                    point: self.add(p),
                    edge: NO_EDGE,
                }
            })
            .collect()
    }

    /// The whole closed surface as one ring, cut open where no hole is.
    fn whole(&mut self, holes: &mut [Flat]) -> Result<Vec<Corner>, FaceError> {
        let mut lo = [0.0; 2];
        let mut hi = [0.0; 2];
        for a in 0..2 {
            if let Some(p) = self.s.period[a] {
                let start = self.s.range[a].map_or(0.0, |r| r.0);
                lo[a] = start + free_gap(holes, a, p, start);
                hi[a] = lo[a] + p;
                for h in holes.iter_mut() {
                    let least = h.c.iter().map(|c| c.uv[a]).fold(f64::INFINITY, f64::min);
                    let k = ((least - lo[a]) / p).floor();
                    let mut by = [0.0; 2];
                    by[a] = -k * p;
                    h.shift(by);
                }
            } else {
                let at: Vec<f64> = self
                    .s
                    .poles
                    .iter()
                    .filter(|p| p.axis == a)
                    .map(|p| p.at)
                    .collect();
                lo[a] = at[0].min(at[1]);
                hi[a] = at[0].max(at[1]);
            }
        }
        let corner = |m: &mut Self, uv: Uv, like: Option<u32>| {
            let point = like.unwrap_or_else(|| {
                let p = m.s.eval(uv[0], uv[1]).0;
                m.add(p)
            });
            Corner {
                uv,
                point,
                edge: NO_EDGE,
            }
        };
        let closed = [0, 1].map(|a| self.s.period[a].is_some());
        // South-west, then round. Corners that are one point in space share it.
        let sw = corner(self, lo, None);
        let se = corner(self, [hi[0], lo[1]], Some(sw.point));
        let nw = corner(self, [lo[0], hi[1]], closed[1].then_some(sw.point));
        let ne = corner(self, hi, Some(nw.point));
        let (sw, se, nw, ne) = if closed[0] {
            (sw, se, nw, ne)
        } else {
            // Poles lie along u, so the two sides are points and the closed direction is v.
            let e = corner(self, [hi[0], lo[1]], None);
            let ne = Corner { uv: hi, ..e };
            let nw = Corner {
                uv: [lo[0], hi[1]],
                ..sw
            };
            (sw, e, nw, ne)
        };
        let side = |m: &mut Self, a: Corner, b: Corner, along: usize| {
            // A side that is a pole has nothing between its ends.
            if closed[1 - along] || closed[along] && a.point != b.point {
                m.cut(a.uv, b.uv)
            } else {
                Vec::new()
            }
        };
        let bottom = side(self, sw, se, 0);
        let left = side(self, sw, nw, 1);
        let moved = |cut: &[Corner], axis: usize, to: f64| -> Vec<Corner> {
            cut.iter()
                .map(|c| {
                    let mut c = *c;
                    c.uv[axis] = to;
                    c
                })
                .collect()
        };
        let right = moved(&left, 0, hi[0]);
        let top = moved(&bottom, 1, hi[1]);
        let mut ring = vec![sw];
        ring.extend(bottom);
        ring.push(se);
        ring.extend(right);
        ring.push(ne);
        ring.extend(top.into_iter().rev());
        ring.push(nw);
        ring.extend(left.into_iter().rev());
        Ok(ring)
    }

    /// Whether the straight cut from `a` to `b` stays clear of every border.
    fn is_clear(&self, a: Uv, b: Uv, loops: &[&Flat]) -> bool {
        let shifts = |axis: usize| {
            let n = if self.s.period[axis].is_some() { 2 } else { 0 };
            (-n..=n).map(move |k| k as f64)
        };
        let p = self.s.period.map(|p| p.unwrap_or(0.0));
        for l in loops {
            let ring = l.unrolled(0, self.turn(l.turns));
            for i in shifts(0) {
                for j in shifts(1) {
                    let d = [i * p[0], j * p[1]];
                    for w in ring.windows(2) {
                        let q = [w[0].uv[0] + d[0], w[0].uv[1] + d[1]];
                        let r = [w[1].uv[0] + d[0], w[1].uv[1] + d[1]];
                        let ends = [a, b];
                        let same = |x: Uv| {
                            ends.iter().any(|e| {
                                (e[0] - x[0]).abs() < 1e-9 * (1.0 + e[0].abs())
                                    && (e[1] - x[1]).abs() < 1e-9 * (1.0 + e[1].abs())
                            })
                        };
                        if same(q) || same(r) {
                            // Leaving along the border is no way across the face.
                            if same(q) && same(r) {
                                return false;
                            }
                            continue;
                        }
                        if side(a, b, q) * side(a, b, r) <= 0.0
                            && side(q, r, a) * side(q, r, b) <= 0.0
                        {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// Opens a face that goes round the surface, between two loops or a loop and a pole.
    fn band(&mut self, mut round: Vec<Flat>, holes: &[Flat]) -> Result<Vec<Corner>, FaceError> {
        let axis = usize::from(round[0].turns[0] == 0);
        let other = 1 - axis;
        if round
            .iter()
            .any(|f| f.turns[other] != 0 || f.turns[axis].abs() != 1)
        {
            return Err(FaceError::Shape("its border winds round more than one way"));
        }
        // On which side of a loop that goes up the face lies.
        let up = if axis == 0 { 1.0 } else { -1.0 };
        if round.len() == 1 {
            let a = round.remove(0);
            return self.cap(&a, holes, axis, up * f64::from(a.turns[axis]));
        }
        if round.len() != 2 || round[0].turns[axis] == round[1].turns[axis] {
            return Err(FaceError::Shape("its borders go round the same way"));
        }
        if round[0].turns[axis] < 0 {
            round.swap(0, 1);
        }
        let mut b = round.remove(1);
        let a = round.remove(0);
        if let Some(p) = self.s.period[other] {
            let gap = up * (b.mean(other) - a.mean(other));
            let mut by = [0.0; 2];
            by[other] = -up * (gap / p).floor() * p;
            b.shift(by);
        }
        let period = self.s.period[axis].unwrap_or(0.0);
        // The shortest cuts first.
        let mut cuts = Vec::new();
        let step = |n: usize| n.div_ceil(48);
        for i in (0..a.c.len()).step_by(step(a.c.len())) {
            let pa = self.points[a.c[i].point as usize];
            let j = (0..b.c.len()).min_by(|x, y| {
                let d = |j: usize| self.points[b.c[j].point as usize].dist(pa);
                d(*x).total_cmp(&d(*y))
            });
            if let Some(j) = j {
                let d = self.points[b.c[j].point as usize].dist(pa);
                cuts.push((d, i, j));
            }
        }
        cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut all: Vec<&Flat> = holes.iter().collect();
        all.extend([&a, &b]);
        for (_, i, j) in cuts {
            let from = a.c[i].uv;
            let mut to = b.c[j].uv;
            let k = ((to[axis] - from[axis]) / period).round();
            to[axis] -= k * period;
            if !self.is_clear(from, to, &all) {
                continue;
            }
            let mut turn = [0.0; 2];
            turn[axis] = period;
            let mut ring = a.unrolled(i, turn);
            let mut back = b.unrolled(j, [-turn[0], -turn[1]]);
            let d = to[axis] + period - back[0].uv[axis];
            for c in &mut back {
                c.uv[axis] += d;
            }
            let cut = self.cut(from, to);
            let far = ring.len() - 1;
            ring[far].edge = NO_EDGE;
            let last = back.len() - 1;
            back[last].edge = NO_EDGE;
            ring.extend(cut.iter().map(|c| {
                let mut c = *c;
                c.uv[axis] += period;
                c
            }));
            ring.extend(back);
            ring.extend(cut.into_iter().rev());
            return Ok(ring);
        }
        Err(FaceError::Shape("no way was found to cut it open"))
    }

    /// Opens a face that goes from a loop around a pole up to the pole.
    fn cap(
        &mut self,
        a: &Flat,
        holes: &[Flat],
        axis: usize,
        way: f64,
    ) -> Result<Vec<Corner>, FaceError> {
        let other = 1 - axis;
        let level = a.mean(other);
        let ahead = |way: f64| {
            self.s
                .poles
                .iter()
                .filter(|p| p.axis == other && (p.at - level) * way > 0.0)
                .min_by(|p, q| (p.at - level).abs().total_cmp(&(q.at - level).abs()))
                .copied()
        };
        let Some(pole) = ahead(way).or_else(|| ahead(-way)) else {
            return Err(FaceError::Shape("one side of it has no border"));
        };
        let mut all: Vec<&Flat> = holes.iter().collect();
        all.push(a);
        let period = self.s.period[axis].unwrap_or(0.0) * f64::from(a.turns[axis]);
        for i in 0..a.c.len() {
            let from = a.c[i].uv;
            let mut to = from;
            to[other] = pole.at;
            if !self.is_clear(from, to, &all) {
                continue;
            }
            let mut turn = [0.0; 2];
            turn[axis] = period;
            let mut ring = a.unrolled(i, turn);
            let far = ring.len() - 1;
            ring[far].edge = NO_EDGE;
            let cut = self.cut(from, to);
            let tip = Corner {
                uv: to,
                point: self.add(pole.point),
                edge: NO_EDGE,
            };
            let mut there = tip;
            there.uv[axis] += period;
            ring.extend(cut.iter().map(|c| {
                let mut c = *c;
                c.uv[axis] += period;
                c
            }));
            ring.extend([there, tip]);
            ring.extend(cut.into_iter().rev());
            return Ok(ring);
        }
        Err(FaceError::Shape("no way was found to cut it open"))
    }

    /// Lines the surface needs along one direction, for places in this box.
    fn lines(&self, axis: usize, lo: Uv, hi: Uv) -> Vec<f64> {
        let ends = vec![lo[axis], hi[axis]];
        if self.s.straight(axis) || hi[axis] - lo[axis] < 1e-12 {
            return ends;
        }
        let breaks = self.s.breaks(axis, lo[axis], hi[axis]);
        let other = 1 - axis;
        let mut best = ends;
        let tries = if self.s.straight(other) { 2 } else { 5 };
        for i in 0..tries {
            let t = (f64::from(i) + 0.5) / f64::from(tries);
            let fixed = lo[other] + (hi[other] - lo[other]) * t;
            let eval = |t: f64| {
                if axis == 0 {
                    let (p, su, _) = self.s.eval(t, fixed);
                    (p, su)
                } else {
                    let (p, _, sv) = self.s.eval(fixed, t);
                    (p, sv)
                }
            };
            let found = follow(&eval, &breaks, self.tol, 2000);
            if found.len() > best.len() {
                best = found;
            }
        }
        best
    }

    /// Fills the rings with triangles.
    fn fill(&mut self, reversed: bool, force: bool) -> Result<FaceMesh, FaceError> {
        let first = self.first;
        if self.rings.is_empty() {
            return Ok(FaceMesh::default());
        }
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for c in self.rings.iter().flatten() {
            for a in 0..2 {
                lo[a] = lo[a].min(c.uv[a]);
                hi[a] = hi[a].max(c.uv[a]);
            }
        }
        if !(lo[0].is_finite() && lo[1].is_finite() && hi[0].is_finite() && hi[1].is_finite()) {
            return Err(FaceError::Shape("its border has no places on the surface"));
        }
        let plane = matches!(self.s.shape, Shape::Plane);
        let lines = [0, 1].map(|a| self.lines(a, lo, hi));
        // One step along each direction is about one unit, so triangles fit the bend.
        let scale = [0, 1].map(|a| {
            if plane {
                1.0
            } else {
                (lines[a].len() - 1) as f64 / (hi[a] - lo[a]).max(1e-12)
            }
        });
        let flat = |uv: Uv| -> P2 { [(uv[0] - lo[0]) * scale[0], (uv[1] - lo[1]) * scale[1]] };
        let mut f = Fill {
            t: Cdt::new(flat(lo), flat(hi)),
            point: vec![0; CORNERS as usize],
            uv: vec![[0.0; 2]; CORNERS as usize],
            edges: BTreeMap::new(),
            slivers: Vec::new(),
            crossing: Vec::new(),
            force,
        };
        let rings = std::mem::take(&mut self.rings);
        for ring in &rings {
            let ids: Vec<u32> = ring
                .iter()
                .map(|c| f.insert(flat(c.uv), c.point, c.uv))
                .collect();
            for (i, c) in ring.iter().enumerate() {
                let n = (i + 1) % ring.len();
                // Two points of the border at one place stay two points, joined by nothing.
                self.keep(&mut f, ids[i], ids[n], c.edge, 0);
            }
        }
        if !f.crossing.is_empty() {
            f.crossing.sort_unstable();
            f.crossing.dedup();
            return Err(FaceError::Crossing(f.crossing));
        }
        let edges = &f.edges;
        f.t.mark(&|a, b| {
            let all = edges.get(&(a.min(b), a.max(b)));
            all.into_iter()
                .flatten()
                .map(|e| if e.0 == a { 1 } else { -1 })
                .sum()
        });
        if !plane {
            self.grid(&mut f, &lines, &flat);
            self.refine(&mut f, &flat);
        }
        if self.points[first..].iter().any(|p| !p.is_finite()) {
            return Err(FaceError::Shape("its surface does not compute"));
        }
        Ok(self.collect(&f, reversed))
    }

    /// Keeps a border piece, split where it runs through a point or over another piece.
    fn keep(&mut self, f: &mut Fill, a: u32, b: u32, edge: u32, depth: u32) {
        if a == b {
            return;
        }
        match f.t.keep(a, b) {
            Ok(()) => {
                let key = (a.min(b), a.max(b));
                f.edges.entry(key).or_default().push((a, b, edge));
            }
            Err(Stop::Through(v)) if depth < 40 => {
                f.slivers.push([a, b, v]);
                self.keep(f, a, v, edge, depth + 1);
                self.keep(f, v, b, edge, depth + 1);
            }
            Err(Stop::Crosses(x, y)) => {
                let key = (x.min(y), x.max(y));
                let there = f.edges.get(&key).cloned().unwrap_or_default();
                let known: Vec<u32> = there
                    .iter()
                    .map(|e| e.2)
                    .chain([edge])
                    .filter(|e| *e != NO_EDGE)
                    .collect();
                if !f.force && !known.is_empty() {
                    f.crossing.extend(known);
                    return;
                }
                if depth >= 40 {
                    return;
                }
                // Both pieces meet at a new point, and a sliver keeps each one whole for the
                // face next door.
                let (pa, pb) = (f.t.p[a as usize], f.t.p[b as usize]);
                let (px, py) = (f.t.p[x as usize], f.t.p[y as usize]);
                let (sx, sy) = (side(pa, pb, px), side(pa, pb, py));
                let k = if sx == sy { 0.5 } else { sx / (sx - sy) };
                let at = [px[0] + (py[0] - px[0]) * k, px[1] + (py[1] - px[1]) * k];
                let (ux, uy) = (f.uv[x as usize], f.uv[y as usize]);
                let uv = [ux[0] + (uy[0] - ux[0]) * k, ux[1] + (uy[1] - ux[1]) * k];
                f.t.release(x, y);
                f.edges.remove(&key);
                let before = f.t.p.len();
                let v = f.t.insert(at);
                if f.t.p.len() > before {
                    let p = self.s.eval(uv[0], uv[1]).0;
                    f.point.push(self.add(p));
                    f.uv.push(uv);
                }
                for (p, q, e) in there {
                    if v != p && v != q {
                        f.slivers.push([p, q, v]);
                        self.keep(f, p, v, e, depth + 1);
                        self.keep(f, v, q, e, depth + 1);
                    } else {
                        self.keep(f, p, q, e, depth + 1);
                    }
                }
                if v != a && v != b {
                    f.slivers.push([a, b, v]);
                    self.keep(f, a, v, edge, depth + 1);
                    self.keep(f, v, b, edge, depth + 1);
                } else {
                    self.keep(f, a, b, edge, depth + 1);
                }
            }
            Err(_) => {}
        }
    }

    /// Adds points where the surface's own lines meet inside the face.
    fn grid(&mut self, f: &mut Fill, lines: &[Vec<f64>; 2], flat: &dyn Fn(Uv) -> P2) {
        let [us, vs] = lines;
        let (nu, nv) = (us.len(), vs.len());
        if nu < 3 || nv < 3 {
            return;
        }
        let skip = ((nu * nv) as f64 / 250_000.0).sqrt().ceil().max(1.0) as usize;
        for (i, u) in us[1..nu - 1].iter().enumerate().step_by(skip) {
            for j in (0..nv - 2).step_by(skip) {
                // Back and forth, so the next point is close to the last.
                let j = if i % 2 == 0 { j } else { nv - 3 - j };
                let uv = [*u, vs[1 + j]];
                let q = flat(uv);
                let Spot::In(t) = f.t.locate(q) else {
                    continue;
                };
                let tri = f.t.tris[t as usize];
                if tri.wind == 0 || f.crowded(&tri, q) {
                    continue;
                }
                let p = self.s.eval(uv[0], uv[1]).0;
                f.t.insert_at(q, Spot::In(t));
                f.point.push(self.add(p));
                f.uv.push(uv);
            }
        }
    }

    /// Splits edges that stray from the surface.
    fn refine(&mut self, f: &mut Fill, flat: &dyn Fn(Uv) -> P2) {
        let cos = crate::math::sin_cos(self.tol.angle * 1.6).1;
        let mut normals: Vec<Option<V3>> = Vec::new();
        let mut added = 0;
        let mut from = 0;
        for _ in 0..10 {
            for i in normals.len()..f.uv.len() {
                normals.push(self.s.normal(f.uv[i]));
            }
            let mut split = Vec::new();
            for t in &f.t.tris {
                if t.wind == 0 {
                    continue;
                }
                for i in 0..3 {
                    let (a, b) = (t.v[i], t.v[(i + 1) % 3]);
                    // Later rounds look only at edges of new points.
                    if a > b || t.kept[i] > 0 || (b as usize) < from {
                        continue;
                    }
                    let (pa, pb) = (f.point[a as usize], f.point[b as usize]);
                    if pa == pb {
                        continue;
                    }
                    let (ua, ub) = (f.uv[a as usize], f.uv[b as usize]);
                    let uv = [0.5 * (ua[0] + ub[0]), 0.5 * (ua[1] + ub[1])];
                    let mid = self.s.eval(uv[0], uv[1]).0;
                    let chord = (self.points[pa as usize] + self.points[pb as usize]) * 0.5;
                    let off = mid.dist(chord);
                    let turns = match (normals[a as usize], normals[b as usize]) {
                        (Some(x), Some(y)) => x.dot(y) < cos,
                        _ => false,
                    };
                    if off > self.tol.chord * 1.2 || (turns && off > self.tol.chord * 0.04) {
                        let (qa, qb) = (flat(ua), flat(ub));
                        if libm::hypot(qa[0] - qb[0], qa[1] - qb[1]) > 0.02 {
                            split.push(uv);
                        }
                    }
                }
            }
            if split.is_empty() || added > 200_000 {
                break;
            }
            from = f.uv.len();
            for uv in split {
                let q = flat(uv);
                let spot = f.t.locate(q);
                let ok = match spot {
                    Spot::In(t) => f.t.tris[t as usize].wind != 0,
                    Spot::Edge(t, i) => {
                        let t = f.t.tris[t as usize];
                        t.wind != 0 && t.kept[i] == 0
                    }
                    Spot::Corner(_) => false,
                };
                if ok {
                    let p = self.s.eval(uv[0], uv[1]).0;
                    f.t.insert_at(q, spot);
                    f.point.push(self.add(p));
                    f.uv.push(uv);
                    added += 1;
                }
            }
        }
    }

    fn collect(&self, f: &Fill, reversed: bool) -> FaceMesh {
        let mut out = FaceMesh::default();
        let mut places: BTreeMap<u32, u32> = BTreeMap::new();
        // Where borders overlap, the face runs backwards. Drawing it so keeps the body closed.
        let inside = f.t.tris.iter().flat_map(|t| {
            let [a, b, c] = t.v;
            let v = if t.wind < 0 { [a, c, b] } else { t.v };
            std::iter::repeat_n(v, usize::from(t.wind.unsigned_abs().min(4)))
        });
        for t in inside.chain(f.slivers.iter().copied()) {
            let p = t.map(|v| f.point[v as usize]);
            if p[0] == p[1] || p[1] == p[2] || p[2] == p[0] {
                continue;
            }
            let mid = t.map(|v| f.uv[v as usize]);
            let mid = [
                (mid[0][0] + mid[1][0] + mid[2][0]) / 3.0,
                (mid[0][1] + mid[1][1] + mid[2][1]) / 3.0,
            ];
            let mut ids = [0, 1, 2].map(|i| {
                let v = t[i];
                if let Some(id) = places.get(&v) {
                    return *id;
                }
                let id = out.points.len() as u32;
                let own = self.s.normal(f.uv[v as usize]);
                if own.is_some() {
                    places.insert(v, id);
                }
                let n = own.or_else(|| self.s.normal(mid)).unwrap_or(self.s.f.z);
                let n = if reversed { -n } else { n };
                out.points.push(p[i]);
                out.normals.push([n.x as f32, n.y as f32, n.z as f32]);
                id
            });
            if reversed {
                ids.swap(1, 2);
            }
            out.triangles.push(ids);
        }
        out
    }
}

/// How far after `start` a closed direction is free of holes: the middle of the widest gap.
fn free_gap(holes: &[Flat], axis: usize, period: f64, start: f64) -> f64 {
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for h in holes {
        let lo = h.c.iter().map(|c| c.uv[axis]).fold(f64::INFINITY, f64::min);
        let hi =
            h.c.iter()
                .map(|c| c.uv[axis])
                .fold(f64::NEG_INFINITY, f64::max);
        let a = (lo - start).rem_euclid(period);
        spans.push((a, a + hi - lo));
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let Some(first) = spans.first().copied() else {
        return 0.0;
    };
    let mut best = (f64::NEG_INFINITY, 0.0);
    let mut end = spans
        .iter()
        .map(|s| s.1 - period)
        .fold(f64::NEG_INFINITY, f64::max);
    for (a, b) in spans.iter().chain([&(first.0 + period, 0.0)]) {
        if a - end > best.0 {
            best = (a - end, 0.5 * (a + end));
        }
        end = end.max(*b);
    }
    best.1
}

/// A border piece: its first point, its second, and the edge behind it.
type Kept = (u32, u32, u32);

/// A triangulation on its way, with the body's point and the place behind each of its points.
struct Fill {
    t: Cdt,
    point: Vec<u32>,
    uv: Vec<Uv>,
    /// The border pieces kept, each with its way and the edge behind it.
    edges: BTreeMap<(u32, u32), Vec<Kept>>,
    /// Flat triangles between a border piece and the point it was split at.
    slivers: Vec<[u32; 3]>,
    crossing: Vec<u32>,
    force: bool,
}

impl Fill {
    fn insert(&mut self, q: P2, point: u32, uv: Uv) -> u32 {
        // Another point of the body may be at this very place, where two borders touch. A step
        // too small to see keeps the two apart, so each border keeps its own points.
        for k in 0..6 {
            let step = f64::from(k * k) * 1e-9;
            let before = self.t.p.len();
            let v = self.t.insert([q[0] + step, q[1] + step * 0.7]);
            if self.t.p.len() > before {
                self.point.push(point);
                self.uv.push(uv);
                return v;
            }
            if self.point[v as usize] == point {
                return v;
            }
        }
        self.t.insert(q)
    }

    /// Whether a grid point is so close to a corner or a border that it makes thin triangles.
    fn crowded(&self, tri: &crate::cdt::Tri, q: P2) -> bool {
        (0..3).any(|i| {
            let a = self.t.p[tri.v[i] as usize];
            let b = self.t.p[tri.v[(i + 1) % 3] as usize];
            let l = libm::hypot(b[0] - a[0], b[1] - a[1]);
            libm::hypot(q[0] - a[0], q[1] - a[1]) < 0.4
                || (tri.kept[i] > 0 && side(a, b, q).abs() < 0.3 * l)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{PI, TAU};

    const TOL: Tolerance = Tolerance {
        chord: 0.01,
        angle: 0.2,
    };

    fn circle(
        points: &mut Vec<V3>,
        f: &dyn Fn(f64) -> V3,
        n: u32,
        back: bool,
        edge: u32,
    ) -> Vec<LoopPoint> {
        let base = points.len() as u32;
        for i in 0..n {
            let k = if back { n - i } else { i };
            points.push(f(TAU * f64::from(k) / f64::from(n)));
        }
        (0..n)
            .map(|i| LoopPoint {
                point: base + i,
                edge,
            })
            .collect()
    }

    fn size(points: &[V3], m: &FaceMesh) -> (f64, f64) {
        let (mut area, mut volume) = (0.0, 0.0);
        for t in &m.triangles {
            let [a, b, c] = t.map(|i| points[m.points[i as usize] as usize]);
            area += (b - a).cross(c - a).len() / 2.0;
            volume += a.dot(b.cross(c)) / 6.0;
        }
        (area, volume)
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 0.008 * b.abs(), "{a} is not {b}");
    }

    #[test]
    fn a_tube_with_no_seam() {
        let s = Surface::new(Frame::WORLD, Shape::Cylinder { r: 2.0 });
        for reversed in [false, true] {
            let mut p = Vec::new();
            let low = circle(&mut p, &|t| s.eval(t, 0.0).0, 40, reversed, 1);
            let high = circle(&mut p, &|t| s.eval(t, 5.0).0, 40, !reversed, 2);
            let m = mesh(&s, &[high, low], reversed, &mut p, TOL, false).unwrap();
            let (area, volume) = size(&p, &m);
            near(area, TAU * 10.0);
            near(
                volume,
                if reversed { -1.0 } else { 1.0 } * TAU * 4.0 * 5.0 / 3.0,
            );
        }
    }

    #[test]
    fn a_whole_sphere_and_one_with_a_hole_in_its_side() {
        let s = Surface::new(Frame::WORLD, Shape::Sphere { r: 3.0 });
        let mut p = Vec::new();
        let m = mesh(&s, &[], false, &mut p, TOL, false).unwrap();
        let (area, volume) = size(&p, &m);
        near(area, 2.0 * TAU * 9.0);
        near(volume, 2.0 * TAU * 9.0);
        // A hole of radius 1 around the x axis, its inside on the left.
        let x = 8.0f64.sqrt();
        let ring = |t: f64| {
            let (a, b) = crate::math::sin_cos(t);
            v3(x, b, a)
        };
        let cap = TAU * 3.0 * (3.0 - x);
        let mut p = Vec::new();
        let hole = circle(&mut p, &ring, 40, true, 1);
        let m = mesh(&s, &[hole], false, &mut p, TOL, false).unwrap();
        near(size(&p, &m).0, 2.0 * TAU * 9.0 - cap);
        let mut p = Vec::new();
        let lid = circle(&mut p, &ring, 40, false, 1);
        let m = mesh(&s, &[lid], false, &mut p, TOL, false).unwrap();
        near(size(&p, &m).0, cap);
        assert_eq!(s.poles[1].at, PI / 2.0);
    }

    #[test]
    fn a_cone_up_to_its_tip() {
        let s = Surface::new(
            Frame::WORLD,
            Shape::Cone {
                r: 3.0,
                slope: -0.5,
            },
        );
        let mut p = Vec::new();
        let low = circle(&mut p, &|t| s.eval(t, 0.0).0, 48, false, 1);
        let m = mesh(&s, &[low], false, &mut p, TOL, false).unwrap();
        near(size(&p, &m).0, PI * 3.0 * 45.0f64.sqrt());
        near(size(&p, &m).1, PI * 9.0 * 6.0 / 3.0);
    }

    #[test]
    fn the_sheets_of_a_ring_that_crosses_itself() {
        // Each sheet up to the plane through its middle: 2 pi small (big a + small sin a).
        for (outer, big) in [(true, 2.0), (false, -2.0f64)] {
            let s = Surface::sheet(Frame::WORLD, 2.0, 6.0, outer);
            let end = libm::acos(-big / 6.0);
            let mut p = Vec::new();
            let low = circle(&mut p, &|t| s.eval(t, 0.0).0, 60, false, 1);
            let m = mesh(&s, &[low], false, &mut p, TOL, false).unwrap();
            near(
                size(&p, &m).0,
                TAU * 6.0 * (big * end + 6.0 * libm::sin(end)),
            );
        }
    }

    #[test]
    fn half_a_torus_either_way_round() {
        let s = Surface::new(
            Frame::WORLD,
            Shape::Torus {
                big: 5.0,
                small: 1.0,
            },
        );
        let whole = TAU * TAU * 5.0;
        for swap in [false, true] {
            // The outer half, then the inner half, between the rings at the top and the bottom.
            let mut p = Vec::new();
            let low = circle(&mut p, &|t| s.eval(t, -PI / 2.0).0, 60, swap, 1);
            let high = circle(&mut p, &|t| s.eval(t, PI / 2.0).0, 60, !swap, 2);
            let m = mesh(&s, &[low, high], false, &mut p, TOL, false).unwrap();
            let part = if swap { -1.0 } else { 1.0 } * 2.0 * TAU;
            near(size(&p, &m).0, whole / 2.0 + part);
            // One quarter the other way, between two rings of the tube.
            let mut p = Vec::new();
            let a = circle(&mut p, &|t| s.eval(0.0, t).0, 32, !swap, 1);
            let b = circle(&mut p, &|t| s.eval(PI / 2.0, t).0, 32, swap, 2);
            let m = mesh(&s, &[a, b], false, &mut p, TOL, false).unwrap();
            near(size(&p, &m).0, whole * if swap { 0.75 } else { 0.25 });
        }
    }

    #[test]
    fn borders_that_cross_ask_for_more_points_then_join() {
        let s = Surface::new(Frame::WORLD, Shape::Plane);
        let ring = |r: f64| {
            move |t: f64| {
                let (a, b) = crate::math::sin_cos(t);
                v3(r * b, r * a, 0.0)
            }
        };
        let mut p = Vec::new();
        let outer = circle(&mut p, &ring(10.0), 8, false, 1);
        let inner = circle(&mut p, &ring(9.9), 90, true, 2);
        let stop = mesh(
            &s,
            &[outer.clone(), inner.clone()],
            false,
            &mut p,
            TOL,
            false,
        );
        assert_eq!(stop.unwrap_err(), FaceError::Crossing(vec![1, 2]));
        let m = mesh(&s, &[outer, inner], false, &mut p, TOL, true).unwrap();
        // Every border piece is still there once, so the faces next door still fit.
        let mut open: BTreeMap<(u32, u32), i32> = BTreeMap::new();
        for t in &m.triangles {
            let t = t.map(|i| m.points[i as usize]);
            for i in 0..3 {
                let (a, b) = (t[i], t[(i + 1) % 3]);
                *open.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
            }
        }
        assert_eq!(open.values().filter(|n| **n != 0).count(), 98);
        assert!(open.iter().all(|(k, n)| *n == 0 || k.1 < 98));
    }
}
