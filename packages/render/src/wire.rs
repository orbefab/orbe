//! A jumper as the viewer's `wire-mesh.tsx` draws it: a tube along three's centripetal
//! Catmull-Rom curve through the session's points, as `TubeGeometry` builds it, and a female
//! housing over each lead's tip.

use crate::draw::{Material, Mesh};
use crate::math::{M4, V3, turn_between, v3};

const WIRE_RADIUS: f64 = 0.5;
/// A female housing's length, and how far it slides over the lead's tip.
pub(crate) const HOUSING: f64 = 14.0;
pub(crate) const INSERT: f64 = 2.5;
const HOUSING_WIDTH: f64 = 2.5;
const RADIAL: usize = 8;
/// The samples three's `Curve.getLengths` takes for arc length.
const ARC_DIVISIONS: usize = 200;

/// three's `CatmullRomCurve3` of `points`, centripetal and open.
struct Curve<'p> {
    points: &'p [V3],
    lengths: Vec<f64>,
}

impl<'p> Curve<'p> {
    fn new(points: &'p [V3]) -> Curve<'p> {
        let mut curve = Curve {
            points,
            lengths: Vec::new(),
        };
        let mut sum = 0.0;
        let mut last = curve.point(0.0);
        let mut lengths = vec![0.0];
        for p in 1..=ARC_DIVISIONS {
            let current = curve.point(p as f64 / ARC_DIVISIONS as f64);
            sum += (current - last).len();
            lengths.push(sum);
            last = current;
        }
        curve.lengths = lengths;
        curve
    }

    fn point(&self, t: f64) -> V3 {
        let points = self.points;
        let l = points.len();
        let p = (l - 1) as f64 * t;
        let mut at = libm::floor(p) as usize;
        let mut weight = p - at as f64;
        if weight == 0.0 && at == l - 1 {
            at = l - 2;
            weight = 1.0;
        }
        let p0 = if at > 0 {
            points[at - 1]
        } else {
            points[0] - points[1] + points[0]
        };
        let p1 = points[at];
        let p2 = points[(at + 1).min(l - 1)];
        let p3 = if at + 2 < l {
            points[at + 2]
        } else {
            points[l - 1] - points[l - 2] + points[l - 1]
        };
        let gap = |a: V3, b: V3| libm::pow((a - b).dot(a - b), 0.25);
        let mut dt0 = gap(p0, p1);
        let mut dt1 = gap(p1, p2);
        let mut dt2 = gap(p2, p3);
        if dt1 < 1e-4 {
            dt1 = 1.0;
        }
        if dt0 < 1e-4 {
            dt0 = dt1;
        }
        if dt2 < 1e-4 {
            dt2 = dt1;
        }
        let axis = |x0: f64, x1: f64, x2: f64, x3: f64| -> f64 {
            let t1 = ((x1 - x0) / dt0 - (x2 - x0) / (dt0 + dt1) + (x2 - x1) / dt1) * dt1;
            let t2 = ((x2 - x1) / dt1 - (x3 - x1) / (dt1 + dt2) + (x3 - x2) / dt2) * dt1;
            let c2 = -3.0 * x1 + 3.0 * x2 - 2.0 * t1 - t2;
            let c3 = 2.0 * x1 - 2.0 * x2 + t1 + t2;
            let w = weight;
            let w2 = w * w;
            x1 + t1 * w + c2 * w2 + c3 * w2 * w
        };
        v3(
            axis(p0.x, p1.x, p2.x, p3.x),
            axis(p0.y, p1.y, p2.y, p3.y),
            axis(p0.z, p1.z, p2.z, p3.z),
        )
    }

    /// three's `getUtoTmapping`: the `t` at a share `u` of the arc length.
    fn t_at(&self, u: f64) -> f64 {
        let lengths = &self.lengths;
        let n = lengths.len();
        let target = u * lengths[n - 1];
        let (mut low, mut high) = (0isize, n as isize - 1);
        while low <= high {
            let i = low + (high - low) / 2;
            let comparison = lengths[i as usize] - target;
            if comparison < 0.0 {
                low = i + 1;
            } else if comparison > 0.0 {
                high = i - 1;
            } else {
                high = i;
                break;
            }
        }
        let i = high.max(0) as usize;
        if lengths[i] == target {
            return i as f64 / (n - 1) as f64;
        }
        let before = lengths[i];
        let after = lengths[(i + 1).min(n - 1)];
        let fraction = if after > before {
            (target - before) / (after - before)
        } else {
            0.0
        };
        (i as f64 + fraction) / (n - 1) as f64
    }

    fn tangent_at(&self, u: f64) -> V3 {
        let t = self.t_at(u);
        let (t1, t2) = ((t - 0.0001).max(0.0), (t + 0.0001).min(1.0));
        (self.point(t2) - self.point(t1)).norm()
    }
}

/// A turn of `angle` about the unit `axis`, as three's `makeRotationAxis`.
fn rotation_axis(axis: V3, angle: f64) -> M4 {
    let (c, s) = (libm::cos(angle), libm::sin(angle));
    let t = 1.0 - c;
    let (x, y, z) = (axis.x, axis.y, axis.z);
    M4([
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0.0],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0.0],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// The tube along `points`, as `TubeGeometry(curve, max(2n, 8), 0.5, 8, false)` builds it.
pub(crate) fn tube(points: &[V3], mat: Material) -> Mesh {
    let curve = Curve::new(points);
    let segments = (points.len() * 2).max(8);
    let tangents: Vec<V3> = (0..=segments)
        .map(|i| curve.tangent_at(i as f64 / segments as f64))
        .collect();
    let t0 = tangents[0];
    let (ax, ay, az) = (t0.x.abs(), t0.y.abs(), t0.z.abs());
    let mut least = f64::MAX;
    let mut pick = v3(0.0, 0.0, 1.0);
    if ax <= least {
        least = ax;
        pick = v3(1.0, 0.0, 0.0);
    }
    if ay <= least {
        least = ay;
        pick = v3(0.0, 1.0, 0.0);
    }
    if az <= least {
        pick = v3(0.0, 0.0, 1.0);
    }
    let side = t0.cross(pick).norm();
    let mut normals = vec![t0.cross(side)];
    let mut binormals = vec![t0.cross(normals[0])];
    for i in 1..=segments {
        let mut normal = normals[i - 1];
        let turn = tangents[i - 1].cross(tangents[i]);
        if turn.len() > f64::EPSILON {
            let theta = libm::acos(tangents[i - 1].dot(tangents[i]).clamp(-1.0, 1.0));
            normal = rotation_axis(turn.norm(), theta).dir(normal);
        }
        normals.push(normal);
        binormals.push(tangents[i].cross(normal));
    }
    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    for i in 0..=segments {
        let centre = curve.point(curve.t_at(i as f64 / segments as f64));
        let (n, b) = (normals[i], binormals[i]);
        for j in 0..=RADIAL {
            let v = j as f64 / RADIAL as f64 * std::f64::consts::TAU;
            let (sin, cos) = (libm::sin(v), -libm::cos(v));
            let normal = (n * cos + b * sin).norm();
            nrm.push(normal.f32());
            pos.push((centre + normal * WIRE_RADIUS).f32());
        }
    }
    let row = (RADIAL + 1) as u32;
    let mut idx = Vec::new();
    for j in 1..=segments as u32 {
        for i in 1..=RADIAL as u32 {
            let a = row * (j - 1) + (i - 1);
            let b = row * j + (i - 1);
            let c = row * j + i;
            let d = row * (j - 1) + i;
            idx.extend_from_slice(&[a, b, d, b, c, d]);
        }
    }
    Mesh {
        pos,
        nrm,
        uv: Vec::new(),
        idx,
        mat,
        printed: false,
        of: None,
        wire: None,
        casts: true,
    }
}

fn plain(pos: Vec<[f32; 3]>, nrm: Vec<[f32; 3]>, idx: Vec<u32>, mat: Material) -> Mesh {
    Mesh {
        pos,
        nrm,
        uv: Vec::new(),
        idx,
        mat,
        printed: false,
        of: None,
        wire: None,
        casts: true,
    }
}

/// A round bump `radius` wide and `height` tall about `at`, such as a solder joint.
pub(crate) fn dome(at: V3, radius: f64, height: f64, mat: Material) -> Mesh {
    const ROWS: u32 = 6;
    const COLUMNS: u32 = 12;
    let (mut pos, mut nrm, mut idx) = (Vec::new(), Vec::new(), Vec::new());
    for row in 0..=ROWS {
        let (s, c) = libm::sincos(f64::from(row) / f64::from(ROWS) * std::f64::consts::PI);
        for column in 0..=COLUMNS {
            let (sin, cos) =
                libm::sincos(f64::from(column) / f64::from(COLUMNS) * std::f64::consts::TAU);
            pos.push((at + v3(s * cos * radius, c * height, s * sin * radius)).f32());
            nrm.push(
                v3(s * cos / radius, c / height, s * sin / radius)
                    .norm()
                    .f32(),
            );
            if row < ROWS && column < COLUMNS {
                let a = row * (COLUMNS + 1) + column;
                let b = a + COLUMNS + 1;
                idx.extend([a, a + 1, b, a + 1, b + 1, b]);
            }
        }
    }
    plain(pos, nrm, idx, mat)
}

/// A straight wire from point to point, round at each corner.
pub(crate) fn straight(points: &[V3], radius: f64, mat: Material) -> Mesh {
    let (mut pos, mut nrm, mut idx) = (Vec::new(), Vec::new(), Vec::new());
    let mut join = |mesh: Mesh| {
        let base = pos.len() as u32;
        pos.extend(mesh.pos);
        nrm.extend(mesh.nrm);
        idx.extend(mesh.idx.into_iter().map(|i| i + base));
    };
    for pair in points.windows(2) {
        let long = (pair[1] - pair[0]).len();
        if long < 1e-6 {
            continue;
        }
        let along = (pair[1] - pair[0]).norm();
        let m = M4::translate(pair[0]).mul(&turn_between(v3(0.0, 1.0, 0.0), along));
        let (mut pos, mut nrm, mut idx) = (Vec::new(), Vec::new(), Vec::new());
        for j in 0..=RADIAL as u32 {
            let (s, c) = libm::sincos(f64::from(j) / RADIAL as f64 * std::f64::consts::TAU);
            for y in [0.0, long] {
                pos.push(m.point(v3(c * radius, y, s * radius)).f32());
                nrm.push(m.dir(v3(c, 0.0, s)).f32());
            }
            if j < RADIAL as u32 {
                let a = 2 * j;
                idx.extend([a, a + 1, a + 2, a + 1, a + 3, a + 2]);
            }
        }
        join(plain(pos, nrm, idx, mat.clone()));
        join(dome(pair[1], radius, radius, mat.clone()));
    }
    plain(pos, nrm, idx, mat)
}

/// A female housing over the lead tip at `at`, whose lead points along `axis`.
pub(crate) fn housing(at: V3, axis: V3, mat: Material) -> Mesh {
    let m = M4::translate(at + axis * (HOUSING / 2.0 - INSERT))
        .mul(&turn_between(v3(0.0, 1.0, 0.0), axis));
    let half = v3(HOUSING_WIDTH / 2.0, HOUSING / 2.0, HOUSING_WIDTH / 2.0);
    let scale = |p: V3| v3(p.x * half.x, p.y * half.y, p.z * half.z);
    // Each face's outward normal and two edges, ordered so the face winds counter-clockwise
    // seen from outside.
    let faces = [
        (v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0)),
        (v3(-1.0, 0.0, 0.0), v3(0.0, 0.0, 1.0), v3(0.0, 1.0, 0.0)),
        (v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0), v3(1.0, 0.0, 0.0)),
        (v3(0.0, -1.0, 0.0), v3(1.0, 0.0, 0.0), v3(0.0, 0.0, 1.0)),
        (v3(0.0, 0.0, 1.0), v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0)),
        (v3(0.0, 0.0, -1.0), v3(0.0, 1.0, 0.0), v3(1.0, 0.0, 0.0)),
    ];
    let (mut pos, mut nrm, mut idx) = (Vec::new(), Vec::new(), Vec::new());
    for (n, u, w) in faces {
        let base = pos.len() as u32;
        let centre = scale(n);
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            pos.push(m.point(centre + scale(u) * a + scale(w) * b).f32());
            nrm.push(m.dir(n).norm().f32());
        }
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    Mesh {
        pos,
        nrm,
        uv: Vec::new(),
        idx,
        mat,
        printed: false,
        of: None,
        wire: None,
        casts: true,
    }
}
