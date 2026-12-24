//! A Delaunay triangulation in the plane that keeps given edges.

use robust::{Coord, incircle, orient2d};

pub type P2 = [f64; 2];

const NONE: u32 = u32::MAX;
/// The three far corners that hold every point.
pub const CORNERS: u32 = 3;

#[derive(Clone, Copy, Debug)]
pub struct Tri {
    /// Corners, counterclockwise.
    pub v: [u32; 3],
    /// The triangle over the edge from corner `i` to the next.
    pub n: [u32; 3],
    /// How often that edge was asked for. Such an edge never moves.
    pub kept: [u8; 3],
    /// How often the borders go round it. Zero is outside.
    pub wind: i8,
}

#[derive(Debug)]
pub struct Cdt {
    pub p: Vec<P2>,
    pub tris: Vec<Tri>,
    /// One triangle at each point.
    at: Vec<u32>,
    last: u32,
}

/// Where a point lies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    In(u32),
    Edge(u32, usize),
    Corner(u32),
}

/// What stopped an edge from going in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stop {
    /// It crosses this kept edge.
    Crosses(u32, u32),
    /// It runs through this point.
    Through(u32),
    /// The triangulation is broken.
    Lost,
}

fn c(p: P2) -> Coord<f64> {
    Coord { x: p[0], y: p[1] }
}

/// Positive when `d` lies left of the line from `a` to `b`.
pub fn side(a: P2, b: P2, d: P2) -> f64 {
    orient2d(c(a), c(b), c(d))
}

impl Cdt {
    /// An empty triangulation for points inside this box.
    pub fn new(min: P2, max: P2) -> Cdt {
        let mid = [0.5 * (min[0] + max[0]), 0.5 * (min[1] + max[1])];
        let r = (max[0] - min[0]).max(max[1] - min[1]).max(1e-9) * 40.0;
        Cdt {
            p: vec![
                [mid[0] - 1.8 * r, mid[1] - r],
                [mid[0] + 1.8 * r, mid[1] - r],
                [mid[0], mid[1] + 2.0 * r],
            ],
            tris: vec![Tri {
                v: [0, 1, 2],
                n: [NONE; 3],
                kept: [0; 3],
                wind: 0,
            }],
            at: vec![0; 3],
            last: 0,
        }
    }

    pub fn locate(&self, p: P2) -> Spot {
        let mut t = self.last;
        let mut from = NONE;
        for _ in 0..self.tris.len() * 2 + 16 {
            let tri = &self.tris[t as usize];
            let s = [0, 1, 2].map(|i| {
                side(
                    self.p[tri.v[i] as usize],
                    self.p[tri.v[(i + 1) % 3] as usize],
                    p,
                )
            });
            let out = (0..3)
                .filter(|i| s[*i] < 0.0 && tri.n[*i] != NONE)
                .max_by_key(|i| tri.n[*i] != from);
            if let Some(i) = out {
                from = t;
                t = tri.n[i];
                continue;
            }
            return Self::spot(t, tri, s);
        }
        // The walk went in a circle, which kept edges can cause. Look at every triangle.
        for (t, tri) in self.tris.iter().enumerate() {
            let s = [0, 1, 2].map(|i| {
                side(
                    self.p[tri.v[i] as usize],
                    self.p[tri.v[(i + 1) % 3] as usize],
                    p,
                )
            });
            if s.iter().all(|s| *s >= 0.0) {
                return Self::spot(t as u32, tri, s);
            }
        }
        Spot::Corner(0)
    }

    fn spot(t: u32, tri: &Tri, s: [f64; 3]) -> Spot {
        match [s[0] == 0.0, s[1] == 0.0, s[2] == 0.0] {
            [true, true, _] => Spot::Corner(tri.v[1]),
            [_, true, true] => Spot::Corner(tri.v[2]),
            [true, _, true] => Spot::Corner(tri.v[0]),
            [true, _, _] => Spot::Edge(t, 0),
            [_, true, _] => Spot::Edge(t, 1),
            [_, _, true] => Spot::Edge(t, 2),
            _ => Spot::In(t),
        }
    }

    /// Adds a point and gives its number, or the number of the point already there.
    pub fn insert(&mut self, p: P2) -> u32 {
        let spot = self.locate(p);
        self.insert_at(p, spot)
    }

    pub fn insert_at(&mut self, p: P2, spot: Spot) -> u32 {
        let id = self.p.len() as u32;
        let mut check = Vec::new();
        match spot {
            Spot::Corner(v) => return v,
            Spot::In(t) => {
                self.p.push(p);
                self.at.push(t);
                let old = self.tris[t as usize];
                let base = self.tris.len() as u32;
                let ids = [t, base, base + 1];
                for i in 0..3 {
                    let tri = Tri {
                        v: [old.v[i], old.v[(i + 1) % 3], id],
                        n: [old.n[i], ids[(i + 1) % 3], ids[(i + 2) % 3]],
                        kept: [old.kept[i], 0, 0],
                        wind: old.wind,
                    };
                    if i == 0 {
                        self.tris[t as usize] = tri;
                    } else {
                        self.tris.push(tri);
                    }
                    self.point_back(old.n[i], t, ids[i]);
                    self.at[old.v[i] as usize] = ids[i];
                    check.push(ids[i]);
                }
            }
            Spot::Edge(t, i) => {
                self.p.push(p);
                self.at.push(t);
                let old = self.tris[t as usize];
                let u = old.n[i];
                let [a, b, d] = [old.v[i], old.v[(i + 1) % 3], old.v[(i + 2) % 3]];
                let kept = old.kept[i];
                let t2 = self.tris.len() as u32;
                // `t` keeps (a, new, d) and `t2` takes (new, b, d).
                let bd = (old.n[(i + 1) % 3], old.kept[(i + 1) % 3]);
                let da = (old.n[(i + 2) % 3], old.kept[(i + 2) % 3]);
                self.tris[t as usize] = Tri {
                    v: [a, id, d],
                    n: [NONE, t2, da.0],
                    kept: [kept, 0, da.1],
                    wind: old.wind,
                };
                self.tris.push(Tri {
                    v: [id, b, d],
                    n: [NONE, bd.0, t],
                    kept: [kept, bd.1, 0],
                    wind: old.wind,
                });
                self.point_back(bd.0, t, t2);
                self.at[a as usize] = t;
                self.at[b as usize] = t2;
                self.at[d as usize] = t;
                check.extend([t, t2]);
                if u != NONE {
                    let far = self.tris[u as usize];
                    let j = (0..3).find(|j| far.n[*j] == t).unwrap_or(0);
                    let e = far.v[(j + 2) % 3];
                    let ae = (far.n[(j + 1) % 3], far.kept[(j + 1) % 3]);
                    let eb = (far.n[(j + 2) % 3], far.kept[(j + 2) % 3]);
                    let u2 = self.tris.len() as u32;
                    // `u` keeps (b, new, e) and `u2` takes (new, a, e).
                    self.tris[u as usize] = Tri {
                        v: [b, id, e],
                        n: [t2, u2, eb.0],
                        kept: [kept, 0, eb.1],
                        wind: far.wind,
                    };
                    self.tris.push(Tri {
                        v: [id, a, e],
                        n: [t, ae.0, u],
                        kept: [kept, ae.1, 0],
                        wind: far.wind,
                    });
                    self.point_back(ae.0, u, u2);
                    self.at[e as usize] = u;
                    self.tris[t as usize].n[0] = u2;
                    self.tris[t2 as usize].n[0] = u;
                    check.extend([u, u2]);
                }
            }
        }
        self.last = self.at[id as usize];
        while let Some(t) = check.pop() {
            // Only the edge across from the new point can be wrong.
            let tri = self.tris[t as usize];
            let Some(k) = (0..3).find(|k| tri.v[*k] == id) else {
                continue;
            };
            let i = (k + 1) % 3;
            if self.wrong(t, i) {
                let u = tri.n[i];
                self.flip(t, i);
                check.extend([t, u]);
            }
        }
        id
    }

    fn point_back(&mut self, t: u32, from: u32, to: u32) {
        if t != NONE {
            for n in &mut self.tris[t as usize].n {
                if *n == from {
                    *n = to;
                }
            }
        }
    }

    /// The far corner over edge `i`, and which edge of the far triangle that is.
    fn over(&self, t: u32, i: usize) -> Option<(u32, usize, u32)> {
        let u = self.tris[t as usize].n[i];
        if u == NONE {
            return None;
        }
        let far = &self.tris[u as usize];
        let j = (0..3).find(|j| far.n[*j] == t)?;
        Some((u, j, far.v[(j + 2) % 3]))
    }

    /// Whether the far corner lies inside the circle, so the edge should turn.
    fn wrong(&self, t: u32, i: usize) -> bool {
        let tri = &self.tris[t as usize];
        if tri.kept[i] > 0 {
            return false;
        }
        let Some((_, _, e)) = self.over(t, i) else {
            return false;
        };
        let [a, b, d] = tri.v.map(|v| c(self.p[v as usize]));
        incircle(a, b, d, c(self.p[e as usize])) > 0.0
    }

    /// Turns edge `i` of `t` within the four corners around it. Afterwards edge 1 of `t` is the
    /// new one.
    fn flip(&mut self, t: u32, i: usize) {
        let Some((u, j, e)) = self.over(t, i) else {
            return;
        };
        let a = self.tris[t as usize];
        let b = self.tris[u as usize];
        let [p, q, d] = [a.v[i], a.v[(i + 1) % 3], a.v[(i + 2) % 3]];
        let edge = |x: &Tri, k: usize| (x.n[k % 3], x.kept[k % 3]);
        let (qd, dp) = (edge(&a, i + 1), edge(&a, i + 2));
        let (pe, eq) = (edge(&b, j + 1), edge(&b, j + 2));
        self.tris[t as usize] = Tri {
            v: [p, e, d],
            n: [pe.0, u, dp.0],
            kept: [pe.1, 0, dp.1],
            wind: a.wind,
        };
        self.tris[u as usize] = Tri {
            v: [q, d, e],
            n: [qd.0, t, eq.0],
            kept: [qd.1, 0, eq.1],
            wind: b.wind,
        };
        self.point_back(pe.0, u, t);
        self.point_back(qd.0, t, u);
        self.at[p as usize] = t;
        self.at[d as usize] = t;
        self.at[e as usize] = t;
        self.at[q as usize] = u;
    }

    /// The triangle and side where the edge between two points runs, if there is one.
    pub fn find_edge(&self, a: u32, b: u32) -> Option<(u32, usize)> {
        self.around(a).find_map(|(t, k)| {
            let v = self.tris[t as usize].v;
            if v[(k + 1) % 3] == b {
                Some((t, k))
            } else if v[(k + 2) % 3] == b {
                Some((t, (k + 2) % 3))
            } else {
                None
            }
        })
    }

    /// The triangles at a point, each with the point's place in it.
    fn around(&self, a: u32) -> impl Iterator<Item = (u32, usize)> {
        let start = self.at[a as usize];
        let place = move |t: u32| (0..3).find(|k| self.tris[t as usize].v[*k] == a);
        let mut t = start;
        let mut done = false;
        let mut left = self.tris.len();
        // One turn counterclockwise. A corner of the whole is open, so it starts over clockwise.
        let mut back = false;
        std::iter::from_fn(move || {
            if done || left == 0 {
                return None;
            }
            left -= 1;
            let k = place(t)?;
            let here = (t, k);
            let n = &self.tris[t as usize].n;
            let mut next = if back { n[k] } else { n[(k + 2) % 3] };
            if next == NONE && !back {
                back = true;
                next = self.tris[start as usize].n[place(start)?];
            }
            if next == NONE || next == start {
                done = true;
            }
            t = next;
            Some(here)
        })
    }

    fn add_kept(&mut self, t: u32, i: usize, by: i8) {
        let change = |k: &mut u8| *k = k.saturating_add_signed(by);
        change(&mut self.tris[t as usize].kept[i]);
        if let Some((u, j, _)) = self.over(t, i) {
            change(&mut self.tris[u as usize].kept[j]);
        }
    }

    /// Lets go of an edge once. It gives how often the edge was kept.
    pub fn release(&mut self, a: u32, b: u32) -> u8 {
        let Some((t, i)) = self.find_edge(a, b) else {
            return 0;
        };
        let n = self.tris[t as usize].kept[i];
        for _ in 0..n {
            self.add_kept(t, i, -1);
        }
        n
    }

    /// Puts the edge from `a` to `b` in and keeps it.
    pub fn keep(&mut self, a: u32, b: u32) -> Result<(), Stop> {
        if let Some((t, i)) = self.find_edge(a, b) {
            self.add_kept(t, i, 1);
            return Ok(());
        }
        let (pa, pb) = (self.p[a as usize], self.p[b as usize]);
        // The triangle at `a` the edge leaves through.
        let mut start = None;
        for (t, k) in self.around(a) {
            let v = self.tris[t as usize].v;
            let (r, l) = (v[(k + 1) % 3], v[(k + 2) % 3]);
            let (sr, sl) = (
                side(pa, pb, self.p[r as usize]),
                side(pa, pb, self.p[l as usize]),
            );
            let ahead = |v: u32| {
                let q = self.p[v as usize];
                (q[0] - pa[0]) * (pb[0] - pa[0]) + (q[1] - pa[1]) * (pb[1] - pa[1]) > 0.0
            };
            if sr == 0.0 && ahead(r) {
                return Err(Stop::Through(r));
            }
            if sl == 0.0 && ahead(l) {
                return Err(Stop::Through(l));
            }
            if sr < 0.0 && sl > 0.0 {
                start = Some((t, (k + 1) % 3));
                break;
            }
        }
        let Some((mut t, mut i)) = start else {
            return Err(Stop::Lost);
        };
        // Every edge on the way.
        let mut cross = Vec::new();
        for _ in 0..=self.tris.len() {
            let tri = &self.tris[t as usize];
            let (r, l) = (tri.v[i], tri.v[(i + 1) % 3]);
            if tri.kept[i] > 0 {
                return Err(Stop::Crosses(r, l));
            }
            cross.push((r, l));
            let Some((u, j, e)) = self.over(t, i) else {
                return Err(Stop::Lost);
            };
            if e == b {
                break;
            }
            let s = side(pa, pb, self.p[e as usize]);
            if s == 0.0 {
                return Err(Stop::Through(e));
            }
            (t, i) = (u, if s < 0.0 { (j + 2) % 3 } else { (j + 1) % 3 });
        }
        // Turn them until none is in the way.
        let mut turned = Vec::new();
        let mut queue: std::collections::VecDeque<(u32, u32)> = cross.into();
        let mut budget = 64 + queue.len() * queue.len().min(4000) * 4;
        while let Some((x, y)) = queue.pop_front() {
            budget -= 1;
            if budget == 0 {
                return Err(Stop::Lost);
            }
            let Some((t, i)) = self.find_edge(x, y) else {
                continue;
            };
            let tri = self.tris[t as usize];
            let Some((_, _, e)) = self.over(t, i) else {
                return Err(Stop::Lost);
            };
            let d = tri.v[(i + 2) % 3];
            let q = |v: u32| self.p[v as usize];
            let convex = side(q(e), q(d), q(tri.v[i])) * side(q(e), q(d), q(tri.v[(i + 1) % 3]))
                < 0.0
                && side(q(tri.v[i]), q(e), q(d)) > 0.0
                && side(q(tri.v[(i + 1) % 3]), q(d), q(e)) > 0.0;
            if !convex {
                queue.push_back((x, y));
                continue;
            }
            self.flip(t, i);
            let (sd, se) = (
                side(pa, pb, self.p[d as usize]),
                side(pa, pb, self.p[e as usize]),
            );
            let ends = [a, b];
            if !ends.contains(&d) && !ends.contains(&e) && sd * se < 0.0 {
                queue.push_back((d, e));
            } else {
                turned.push((d, e));
            }
        }
        let Some((t, i)) = self.find_edge(a, b) else {
            return Err(Stop::Lost);
        };
        self.add_kept(t, i, 1);
        // Make the turned edges fit their circles again.
        let mut budget = 64 + turned.len() * 64;
        while let Some((x, y)) = turned.pop() {
            budget -= 1;
            if budget == 0 {
                break;
            }
            if let Some((t, i)) = self.find_edge(x, y)
                && self.wrong(t, i)
            {
                let u = self.tris[t as usize].n[i];
                self.flip(t, i);
                for (t, k) in [(t, 0), (t, 2), (u, 0), (u, 2)] {
                    let v = self.tris[t as usize].v;
                    turned.push((v[k], v[(k + 1) % 3]));
                }
            }
        }
        Ok(())
    }

    /// Counts how often the borders go round each triangle. `net` says how often a kept edge runs
    /// from its first point to its second, less how often it runs back.
    pub fn mark(&mut self, net: &dyn Fn(u32, u32) -> i8) {
        let mut seen = vec![false; self.tris.len()];
        let start = self.at[0];
        seen[start as usize] = true;
        let mut todo = vec![start];
        while let Some(t) = todo.pop() {
            let tri = self.tris[t as usize];
            for i in 0..3 {
                let n = tri.n[i];
                if n != NONE && !seen[n as usize] {
                    seen[n as usize] = true;
                    let step = if tri.kept[i] > 0 {
                        net(tri.v[i], tri.v[(i + 1) % 3])
                    } else {
                        0
                    };
                    self.tris[n as usize].wind = tri.wind.saturating_sub(step);
                    todo.push(n);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that neighbours point at each other and no triangle is turned over.
    fn sound(c: &Cdt) {
        for (t, tri) in c.tris.iter().enumerate() {
            let [a, b, d] = tri.v.map(|v| c.p[v as usize]);
            assert!(side(a, b, d) > 0.0, "triangle {t} is flat or turned over");
            for i in 0..3 {
                if tri.n[i] != NONE {
                    let far = &c.tris[tri.n[i] as usize];
                    let j = (0..3).find(|j| far.n[*j] == t as u32).unwrap();
                    assert_eq!(far.v[j], tri.v[(i + 1) % 3]);
                    assert_eq!(far.v[(j + 1) % 3], tri.v[i]);
                    assert_eq!(far.kept[j], tri.kept[i]);
                }
            }
        }
    }

    fn area(c: &Cdt) -> f64 {
        c.tris
            .iter()
            .map(|t| {
                let [a, b, d] = t.v.map(|v| c.p[v as usize]);
                0.5 * side(a, b, d) * f64::from(t.wind)
            })
            .sum()
    }

    fn ring(c: &mut Cdt, pts: &[P2]) -> Vec<u32> {
        let ids: Vec<u32> = pts.iter().map(|p| c.insert(*p)).collect();
        for i in 0..ids.len() {
            c.keep(ids[i], ids[(i + 1) % ids.len()]).unwrap();
        }
        ids
    }

    fn mark(c: &mut Cdt, rings: &[Vec<u32>]) {
        let runs = |a: u32, b: u32| {
            let after = |r: &Vec<u32>, i: usize| r[(i + 1) % r.len()];
            rings
                .iter()
                .any(|r| (0..r.len()).any(|i| r[i] == a && after(r, i) == b))
        };
        c.mark(&|a, b| i8::from(runs(a, b)) - i8::from(runs(b, a)));
    }

    #[test]
    fn a_grid_with_a_hole_keeps_its_area() {
        let mut c = Cdt::new([0.0, 0.0], [10.0, 10.0]);
        for i in 1..10 {
            for j in 1..10 {
                c.insert([f64::from(i), f64::from(j)]);
            }
        }
        let outer = ring(
            &mut c,
            &[[0.0, 0.0], [10.0, 0.5], [10.0, 10.0], [0.0, 10.0]],
        );
        let inner = ring(&mut c, &[[3.1, 3.2], [3.3, 7.7], [7.2, 6.9], [6.8, 3.4]]);
        mark(&mut c, &[outer, inner]);
        sound(&c);
        let hole =
            side([3.1, 3.2], [7.2, 6.9], [3.3, 7.7]) + side([3.1, 3.2], [6.8, 3.4], [7.2, 6.9]);
        assert!((area(&c) - 97.5 + 0.5 * hole).abs() < 1e-9);
    }

    #[test]
    fn scattered_points_and_a_star() {
        let mut c = Cdt::new([-1.0, -1.0], [1.0, 1.0]);
        let mut x = 12_345_u64;
        let mut next = || {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695);
            (x >> 40) as f64 / f64::from(1 << 23) - 1.0
        };
        for _ in 0..500 {
            c.insert([next(), next()]);
        }
        let star: Vec<P2> = (0..60)
            .map(|i| {
                let (s, k) = crate::math::sin_cos(f64::from(i) * 0.1 * crate::math::PI / 3.0);
                let r = if i % 2 == 0 { 0.95 } else { 0.2 };
                [r * k, r * s]
            })
            .collect();
        let star_ids = ring(&mut c, &star);
        mark(&mut c, &[star_ids]);
        sound(&c);
        let want: f64 = (0..60)
            .map(|i| {
                let (a, b) = (star[i], star[(i + 1) % 60]);
                0.5 * (a[0] * b[1] - a[1] * b[0])
            })
            .sum();
        assert!((area(&c) - want).abs() < 1e-9);
    }

    #[test]
    fn says_what_is_in_the_way() {
        let mut c = Cdt::new([0.0, 0.0], [4.0, 4.0]);
        let v: Vec<u32> = [[0.0, 0.0], [4.0, 4.0], [0.0, 4.0], [4.0, 0.0], [2.0, 2.0]]
            .iter()
            .map(|p| c.insert(*p))
            .collect();
        assert_eq!(c.keep(v[0], v[1]), Err(Stop::Through(v[4])));
        assert_eq!(c.insert([2.0, 2.0]), v[4]);
        let mut c = Cdt::new([0.0, 0.0], [4.0, 4.0]);
        let v: Vec<u32> = [[0.0, 0.0], [4.0, 4.0], [0.0, 4.0], [4.0, 0.0]]
            .iter()
            .map(|p| c.insert(*p))
            .collect();
        c.keep(v[0], v[1]).unwrap();
        let stop = c.keep(v[2], v[3]).unwrap_err();
        assert!(matches!(stop, Stop::Crosses(..)));
        assert_eq!(c.release(v[0], v[1]), 1);
        c.keep(v[2], v[3]).unwrap();
        sound(&c);
    }
}
