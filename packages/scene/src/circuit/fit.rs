//! Whether a printed part's mesh fits the parts around it.
//!
//! A keepout and a body are oriented boxes. Each box pulls back [`MARGIN_MM`] a side, so a face
//! that only touches is a fit, and a depth adds that back. The mesh's triangles are clipped to
//! the box. Along each axis, solid holds where a piece of surface is and in each gap between
//! pieces that one point inside the solid shows it fills, and the depth is how far that runs in
//! from the faces the solid enters by. A point is inside the solid by the winding number of
//! three rays, so a face drawn twice still counts once. The tests use add, subtract, multiply,
//! divide, compare and `sqrt`, which IEEE 754 rounds the same on every target.

use std::cmp::Ordering;
use std::f64::consts::FRAC_1_SQRT_2;

use serde_json::Value;

use super::footprint::{Aabb, Mat4, NodeBox, four, three};
use super::frame::Frame;
use super::plug::turn;

/// How far a box pulls back on each side, in mm, before the test. A face that touches a box on
/// the clock case overshoots it by float noise under 1e-6 mm, and a 0.1 mm cut still reaches
/// past the pulled-back face. An axis thinner than two margins pulls back half its size
/// instead, so a thin body is still checked.
const MARGIN_MM: f64 = 0.05;

/// A gap this thin between two stretches of surface along an axis, in mm, is float noise
/// where two faces meet, and joins them. A float position in metres is good to about 1e-5 mm.
const SEAM_MM: f64 = 1e-4;

/// glTF's -90 degree turn about X to +Y up, the one transform the root node may carry.
const TURN: [f64; 4] = [-FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2];
/// How far each of the root's numbers may sit from [`TURN`], as the viewer allows.
const TURN_TOLERANCE: f64 = 1e-6;

/// One triangle of a mesh, in mm.
#[derive(Clone, Copy)]
pub(super) struct Tri {
    p: [[f64; 3]; 3],
}

/// An oriented box: `axis` is three unit directions, `half` their extents from `centre`.
#[derive(Clone, Copy)]
pub(super) struct Obb {
    centre: [f64; 3],
    axis: [[f64; 3]; 3],
    half: [f64; 3],
}

/// Triangles of one mesh, with each triangle's bounds kept beside it.
pub(super) struct Mesh {
    tris: Vec<Tri>,
    bound: Vec<Aabb>,
    all: Aabb,
}

/// How far a mesh's solid reaches into a box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Reach {
    /// This many mm in from the faces it enters by.
    Depth(f64),
    /// The box is solid all through.
    Full,
}

impl Reach {
    /// Whether this goes further than `other`.
    pub(super) fn deeper(self, other: Reach) -> bool {
        match (self, other) {
            (Reach::Full, Reach::Depth(_)) => true,
            (Reach::Depth(a), Reach::Depth(b)) => a > b,
            _ => false,
        }
    }
}

/// Why a printed part's GLB gives no mesh to check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unread {
    /// The bytes are not a binary glTF this reader takes.
    NotGlb,
    /// The scene has this many root nodes, not one.
    Roots(usize),
    /// The root carries more than glTF's turn to +Y up.
    RootTurn,
    /// The root node holds a mesh itself.
    RootMesh,
}

impl Obb {
    /// This box, which is in some frame, placed by `frame`.
    pub(super) fn placed(&self, frame: &Frame) -> Obb {
        Obb {
            centre: frame.point(self.centre),
            axis: self.axis.map(|axis| turn(&frame.turn, axis)),
            half: self.half,
        }
    }

    /// `point` in this box's own frame.
    fn local(&self, point: [f64; 3]) -> [f64; 3] {
        let from = sub(point, self.centre);
        self.axis.map(|axis| dot(from, axis))
    }
}

/// The oriented box of an axis-aligned box in `frame`.
pub(super) fn obb_of(min: [f64; 3], max: [f64; 3], frame: &Frame) -> Obb {
    let centre = [0, 1, 2].map(|k| (min[k] + max[k]) * 0.5);
    let half = [0, 1, 2].map(|k| (max[k] - min[k]) * 0.5);
    Obb {
        centre: frame.point(centre),
        axis: frame.axes(),
        half,
    }
}

/// A body primitive's box in its part's frame, in mm. `None` when its node flattens an axis or
/// a number is not finite.
pub(super) fn obb_of_node(node: &NodeBox) -> Option<Obb> {
    let mid = [0, 1, 2].map(|k| (node.min[k] + node.max[k]) * 0.5);
    let span = [0, 1, 2].map(|k| (node.max[k] - node.min[k]) * 0.5);
    let centre = node.node.apply(mid).map(|metres| metres * 1000.0);
    let mut axis = [[0.0; 3]; 3];
    let mut half = [0.0; 3];
    for k in 0..3 {
        let column = node.node.column(k);
        let len = dot(column, column).sqrt();
        if !len.is_finite() || len <= 1e-12 {
            return None;
        }
        axis[k] = column.map(|component| component / len);
        half[k] = span[k] * len * 1000.0;
    }
    let finite = centre.iter().chain(&half).all(|value| value.is_finite());
    (finite && half.iter().all(|extent| *extent >= 0.0)).then_some(Obb { centre, axis, half })
}

/// `local` triangles, which are in a part's frame, placed by `frame`.
pub(super) fn placed_mesh(local: &[Tri], frame: &Frame) -> Mesh {
    let tris: Vec<Tri> = local
        .iter()
        .map(|tri| Tri {
            p: tri.p.map(|point| frame.point(point)),
        })
        .collect();
    let bound: Vec<Aabb> = tris.iter().map(tri_bounds).collect();
    let all = union_bounds(&bound).unwrap_or(Aabb {
        min: [0.0; 3],
        max: [0.0; 3],
    });
    Mesh { tris, bound, all }
}

/// How far the solid `mesh` encloses reaches into `solid`. `None` when it stays out or only
/// touches.
pub(super) fn reach(solid: &Obb, mesh: &Mesh) -> Option<Reach> {
    reach_past(solid, mesh, MARGIN_MM)
}

/// [`reach`], with each side of `solid` pulled back `margin` mm.
fn reach_past(solid: &Obb, mesh: &Mesh, margin: f64) -> Option<Reach> {
    let pull = solid.half.map(|extent| {
        if extent > 2.0 * margin {
            margin
        } else {
            extent * 0.5
        }
    });
    let half = [0, 1, 2].map(|k| solid.half[k] - pull[k]);
    let inner = Obb { half, ..*solid };
    let bounds = obb_bounds(&inner);
    if misses(&bounds, &mesh.all) {
        return None;
    }
    // The surface inside the box: its bounds and, along each axis, the span of each piece.
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut spans: [Vec<(f64, f64)>; 3] = Default::default();
    let mut poly = Vec::with_capacity(9);
    let mut spare = Vec::with_capacity(9);
    for (tri, bound) in mesh.tris.iter().zip(&mesh.bound) {
        if misses(&bounds, bound) {
            continue;
        }
        clip(
            tri.p.map(|point| inner.local(point)),
            &half,
            &mut poly,
            &mut spare,
        );
        if !has_area(&poly) {
            continue;
        }
        for k in 0..3 {
            let (from, to) = poly
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(from, to), point| {
                    (from.min(point[k]), to.max(point[k]))
                });
            lo[k] = lo[k].min(from);
            hi[k] = hi[k].max(to);
            spans[k].push((from, to));
        }
    }
    if spans[0].is_empty() {
        return inside(inner.centre, mesh).then_some(Reach::Full);
    }
    // How far solid runs in from each face of each axis, `None` for a face it does not meet.
    let runs = [0, 1, 2].map(|k| {
        let stretches = stretches(&inner, k, &mut spans[k], mesh);
        let from_low = stretches
            .first()
            .filter(|first| first.0 <= -half[k])
            .map(|first| first.1 + half[k]);
        let from_high = stretches
            .last()
            .filter(|last| last.1 >= half[k])
            .map(|last| half[k] - last.0);
        (from_low, from_high)
    });
    // Solid that enters by one face of an axis reaches as far as it runs in from that face.
    let entered = (0..3)
        .filter_map(|k| match runs[k] {
            (Some(run), None) | (None, Some(run)) => Some(run + pull[k]),
            _ => None,
        })
        .reduce(f64::min);
    if let Some(depth) = entered {
        return Some(Reach::Depth(depth));
    }
    let through = |k: usize| runs[k].0.is_some_and(|run| run >= 2.0 * half[k]);
    if (0..3).all(through) && inside(inner.centre, mesh) {
        return Some(Reach::Full);
    }
    // Solid that enters by both faces of an axis and stops short of the far one reaches as far
    // as its longer run. Solid that meets neither face reaches as far as it spans. Solid that
    // runs through every axis it meets reaches through the box's thinnest side.
    let depth = (0..3)
        .filter_map(|k| match runs[k] {
            (Some(low), Some(high)) => (!through(k)).then(|| low.max(high) + pull[k]),
            (None, None) => Some(hi[k] - lo[k]),
            _ => None,
        })
        .reduce(f64::max)
        .unwrap_or_else(|| {
            solid
                .half
                .iter()
                .fold(f64::INFINITY, |thin, extent| thin.min(2.0 * extent))
        });
    Some(Reach::Depth(depth))
}

/// The stretches along axis `k` of `inner` that hold solid, low to high: each piece of surface
/// `spans` lists, and each gap between them that solid fills. No surface crosses a gap, so one
/// point tells whether solid fills all of it.
fn stretches(inner: &Obb, k: usize, spans: &mut [(f64, f64)], mesh: &Mesh) -> Vec<(f64, f64)> {
    spans.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let filled = |from: f64, to: f64| {
        let at = (from + to) * 0.5;
        inside(
            [0, 1, 2].map(|j| inner.centre[j] + inner.axis[k][j] * at),
            mesh,
        )
    };
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut join = |from: f64, to: f64| match out.last_mut() {
        Some(last) if from <= last.1 => last.1 = last.1.max(to),
        _ => out.push((from, to)),
    };
    let end = inner.half[k];
    let mut at = -end;
    for &(from, to) in spans.iter() {
        if from > at + SEAM_MM {
            if filled(at, from) {
                join(at, from);
            }
            join(from, to);
        } else {
            join(at.min(from), to);
        }
        at = at.max(to);
    }
    if end > at + SEAM_MM {
        if filled(at, end) {
            join(at, end);
        }
    } else {
        join(at, end);
    }
    out
}

/// `mm` to the nearest tenth, and at least a tenth when a hit is real but shallower than that.
pub(super) fn shown(mm: f64) -> f64 {
    let tenths = (mm * 10.0).round() / 10.0;
    if tenths < 0.1 { 0.1 } else { tenths }
}

/// How many edges of `tris` lack a partner. A closed mesh walks each edge once each way, so
/// an open hole, or a face turned the wrong way, leaves some unpaired.
pub(super) fn open_edges(tris: &[Tri]) -> usize {
    let key = |point: [f64; 3]| point.map(|component| (component + 0.0).to_bits());
    let mut edges: Vec<([u64; 3], [u64; 3], i64)> = Vec::with_capacity(tris.len() * 3);
    for tri in tris {
        let [a, b, c] = tri.p.map(key);
        if a == b || b == c || c == a {
            continue;
        }
        for (from, to) in [(a, b), (b, c), (c, a)] {
            if from < to {
                edges.push((from, to, 1));
            } else {
                edges.push((to, from, -1));
            }
        }
    }
    edges.sort_unstable();
    let mut open = 0;
    let mut at = 0;
    while at < edges.len() {
        let (from, to, _) = edges[at];
        let mut ways = 0;
        while at < edges.len() && edges[at].0 == from && edges[at].1 == to {
            ways += edges[at].2;
            at += 1;
        }
        if ways != 0 {
            open += 1;
        }
    }
    open
}

/// Whether `tris` enclose next to no volume for their size, as when every face is drawn both
/// ways round.
pub(super) fn encloses_nothing(tris: &[Tri]) -> bool {
    let volume = signed_volume(tris);
    let bound: Vec<Aabb> = tris.iter().map(tri_bounds).collect();
    let Some(all) = union_bounds(&bound) else {
        return true;
    };
    let size: f64 = (0..3).map(|k| all.max[k] - all.min[k]).product();
    volume.abs().partial_cmp(&(size * 1e-6)) != Some(Ordering::Greater)
}

/// The volume `tris` enclose, in mm³, below zero for a mesh turned inside out.
fn signed_volume(tris: &[Tri]) -> f64 {
    tris.iter()
        .map(|tri| dot(tri.p[0], cross(tri.p[1], tri.p[2])))
        .sum::<f64>()
        / 6.0
}

/// `poly` becomes `tri`, given in a box's frame, cut to the box of half sizes `half`. A cut
/// point lands exactly on the face it was cut at.
fn clip(tri: [[f64; 3]; 3], half: &[f64; 3], poly: &mut Vec<[f64; 3]>, spare: &mut Vec<[f64; 3]>) {
    poly.clear();
    poly.extend(tri);
    for k in 0..3 {
        for sign in [-1.0, 1.0] {
            spare.clear();
            let count = poly.len();
            for index in 0..count {
                let a = poly[index];
                let b = poly[(index + 1) % count];
                let past_a = sign * a[k] - half[k];
                let past_b = sign * b[k] - half[k];
                if past_a <= 0.0 {
                    spare.push(a);
                }
                if (past_a < 0.0 && past_b > 0.0) || (past_a > 0.0 && past_b < 0.0) {
                    let t = past_a / (past_a - past_b);
                    let mut cut = [0, 1, 2].map(|j| a[j] + (b[j] - a[j]) * t);
                    cut[k] = sign * half[k];
                    spare.push(cut);
                }
            }
            std::mem::swap(poly, spare);
            if poly.is_empty() {
                return;
            }
        }
    }
}

/// Whether a clipped polygon covers any area, rather than a point or a line on the box.
fn has_area(poly: &[[f64; 3]]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut area = [0.0; 3];
    for index in 1..poly.len() - 1 {
        let part = cross(sub(poly[index], poly[0]), sub(poly[index + 1], poly[0]));
        area = [0, 1, 2].map(|k| area[k] + part[k]);
    }
    dot(area, area) > 1e-18
}

/// Whether `point` is in the solid: at least two of three rays have a winding number other
/// than zero.
fn inside(point: [f64; 3], mesh: &Mesh) -> bool {
    let mut votes = 0;
    for dir in ray_dirs() {
        let mut winding: i64 = 0;
        for (tri, bound) in mesh.tris.iter().zip(&mesh.bound) {
            if slab(point, dir, bound)
                && let Some(side) = crossing(point, dir, tri)
            {
                winding += side;
            }
        }
        if winding != 0 {
            votes += 1;
        }
    }
    votes >= 2
}

fn ray_dirs() -> [[f64; 3]; 3] {
    // Unequal components, so a ray through a box centre misses the diagonals of its faces.
    let raw: [[f64; 3]; 3] = [[3.0, 0.4, 0.9], [0.5, 3.0, 0.8], [0.7, 0.3, 3.0]];
    raw.map(|dir| {
        let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
        dir.map(|component| component / len)
    })
}

/// +1 where a ray leaves through a triangle, -1 where it enters, taking a triangle's outside as
/// the side its corners turn counterclockwise from. `None` when it misses.
fn crossing(origin: [f64; 3], dir: [f64; 3], tri: &Tri) -> Option<i64> {
    let edge1 = sub(tri.p[1], tri.p[0]);
    let edge2 = sub(tri.p[2], tri.p[0]);
    let pvec = cross(dir, edge2);
    let det = dot(edge1, pvec);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let tvec = sub(origin, tri.p[0]);
    let u = dot(tvec, pvec) * inv;
    let qvec = cross(tvec, edge1);
    let v = dot(dir, qvec) * inv;
    // The boundary is left out, so a ray that skims an edge is not counted twice.
    if u < 0.0 || v < 0.0 || u + v >= 1.0 {
        return None;
    }
    let distance = dot(edge2, qvec) * inv;
    (distance > 1e-8).then_some(if det < 0.0 { 1 } else { -1 })
}

fn slab(origin: [f64; 3], dir: [f64; 3], bound: &Aabb) -> bool {
    let mut enter: f64 = 0.0;
    let mut leave = f64::INFINITY;
    for k in 0..3 {
        if dir[k].abs() < 1e-15 {
            if origin[k] < bound.min[k] || origin[k] > bound.max[k] {
                return false;
            }
            continue;
        }
        let inv = 1.0 / dir[k];
        let mut near = (bound.min[k] - origin[k]) * inv;
        let mut far = (bound.max[k] - origin[k]) * inv;
        if near > far {
            std::mem::swap(&mut near, &mut far);
        }
        enter = enter.max(near);
        leave = leave.min(far);
        if enter > leave {
            return false;
        }
    }
    leave >= 0.0
}

fn obb_bounds(box_: &Obb) -> Aabb {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            for z in [-1.0, 1.0] {
                let point = [0, 1, 2].map(|k| {
                    box_.centre[k]
                        + box_.axis[0][k] * box_.half[0] * x
                        + box_.axis[1][k] * box_.half[1] * y
                        + box_.axis[2][k] * box_.half[2] * z
                });
                for k in 0..3 {
                    min[k] = min[k].min(point[k]);
                    max[k] = max[k].max(point[k]);
                }
            }
        }
    }
    Aabb { min, max }
}

fn tri_bounds(tri: &Tri) -> Aabb {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for point in tri.p {
        for k in 0..3 {
            min[k] = min[k].min(point[k]);
            max[k] = max[k].max(point[k]);
        }
    }
    Aabb { min, max }
}

fn union_bounds(boxes: &[Aabb]) -> Option<Aabb> {
    let mut iter = boxes.iter();
    let mut all = *iter.next()?;
    for bound in iter {
        for k in 0..3 {
            all.min[k] = all.min[k].min(bound.min[k]);
            all.max[k] = all.max[k].max(bound.max[k]);
        }
    }
    Some(all)
}

fn misses(a: &Aabb, b: &Aabb) -> bool {
    (0..3).any(|k| a.max[k] < b.min[k] || b.max[k] < a.min[k])
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Triangles of a GLB, in the part frame, in mm.
///
/// The GLB must hold one root node that carries only glTF's turn to +Y up and no mesh of its
/// own, as the viewer takes it. The vertex numbers stay in the part frame, so that turn is not
/// applied. Each node under the root applies its own transform.
pub(super) fn mesh_triangles(glb: &[u8]) -> Result<Vec<Tri>, Unread> {
    let (json, bin) = glb_parts(glb).ok_or(Unread::NotGlb)?;
    let nodes = json
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let scene = json.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
    let roots = json
        .get("scenes")
        .and_then(|scenes| scenes.get(scene))
        .and_then(|scene| scene.get("nodes"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let [root] = roots else {
        return Err(Unread::Roots(roots.len()));
    };
    let Some(root) = root.as_u64().and_then(|index| nodes.get(index as usize)) else {
        return Err(Unread::Roots(0));
    };
    if root.get("mesh").is_some() {
        return Err(Unread::RootMesh);
    }
    if !only_turn(root) {
        return Err(Unread::RootTurn);
    }
    let root_index = roots[0].as_u64().unwrap_or(0) as usize;
    let mut out = Vec::new();
    let mut stack: Vec<(usize, Mat4, usize)> = root
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .rev()
        .filter_map(|child| {
            child
                .as_u64()
                .map(|index| (index as usize, Mat4::IDENTITY, 1))
        })
        .collect();
    let mut ancestors = vec![root_index];
    let mut visits = 0;
    while let Some((index, parent, depth)) = stack.pop() {
        ancestors.truncate(depth);
        if ancestors.contains(&index) {
            continue;
        }
        let Some(node) = nodes.get(index) else {
            continue;
        };
        visits += 1;
        if visits > nodes.len() {
            break;
        }
        ancestors.push(index);
        let world = parent.mul(&Mat4::from_gltf_node(node));
        if let Some(mesh) = node.get("mesh").and_then(Value::as_u64) {
            emit_mesh(&json, bin, mesh, &world, &mut out);
        }
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children.iter().rev() {
                if let Some(child) = child.as_u64() {
                    stack.push((child as usize, world, depth + 1));
                }
            }
        }
    }
    Ok(out)
}

/// Whether a root node carries glTF's turn to +Y up and nothing else, as the viewer checks it.
fn only_turn(node: &Value) -> bool {
    if let Some(matrix) = node.get("matrix") {
        // The same turn as a column-major matrix: X stays, Y takes Z, Z takes -Y.
        let want = [
            1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let Some(items) = matrix.as_array().filter(|items| items.len() == 16) else {
            return false;
        };
        return items
            .iter()
            .zip(want)
            .enumerate()
            .all(|(index, (item, want))| {
                item.as_f64().is_some_and(|value| {
                    if (12..15).contains(&index) {
                        value == 0.0
                    } else {
                        (value - want).abs() < TURN_TOLERANCE
                    }
                })
            });
    }
    let turned = node.get("rotation").and_then(four).is_some_and(|q| {
        q.iter()
            .zip(TURN)
            .all(|(got, want)| (got - want).abs() < TURN_TOLERANCE)
    });
    let unshifted = node
        .get("translation")
        .is_none_or(|shift| three(shift).is_some_and(|shift| shift.iter().all(|v| *v == 0.0)));
    let unscaled = node
        .get("scale")
        .is_none_or(|scale| three(scale).is_some_and(|scale| scale.iter().all(|v| *v == 1.0)));
    turned && unshifted && unscaled
}

fn glb_parts(glb: &[u8]) -> Option<(Value, &[u8])> {
    if glb.len() < 20 || &glb[..4] != b"glTF" || &glb[16..20] != b"JSON" {
        return None;
    }
    let json_len = u32::from_le_bytes(glb[12..16].try_into().ok()?) as usize;
    let json_end = 20 + json_len;
    let json = serde_json::from_slice(glb.get(20..json_end)?).ok()?;
    if glb.len() < json_end + 8 || &glb[json_end + 4..json_end + 8] != b"BIN\0" {
        return Some((json, &[]));
    }
    let bin_len = u32::from_le_bytes(glb[json_end..json_end + 4].try_into().ok()?) as usize;
    let bin_at = json_end + 8;
    let bin = glb.get(bin_at..bin_at + bin_len).unwrap_or(&[]);
    Some((json, bin))
}

fn emit_mesh(json: &Value, bin: &[u8], mesh: u64, world: &Mat4, out: &mut Vec<Tri>) {
    let Some(prims) = json
        .get("meshes")
        .and_then(|meshes| meshes.get(mesh as usize))
        .and_then(|mesh| mesh.get("primitives"))
        .and_then(Value::as_array)
    else {
        return;
    };
    for prim in prims {
        if prim.get("mode").and_then(Value::as_u64).unwrap_or(4) != 4 {
            continue;
        }
        let Some(pos_index) = prim
            .get("attributes")
            .and_then(|attrs| attrs.get("POSITION"))
            .and_then(Value::as_u64)
        else {
            continue;
        };
        let Some(pos) = read_vec3(json, bin, pos_index) else {
            continue;
        };
        let indices = prim
            .get("indices")
            .and_then(Value::as_u64)
            .and_then(|index| read_indices(json, bin, index))
            .unwrap_or_else(|| (0..pos.len() as u32).collect());
        let mut cursor = 0;
        while cursor + 2 < indices.len() {
            let picked =
                [0, 1, 2].map(|offset| pos.get(indices[cursor + offset] as usize).copied());
            cursor += 3;
            let [Some(a), Some(b), Some(c)] = picked else {
                continue;
            };
            let p = [a, b, c].map(|point| {
                let placed = world.apply(point);
                placed.map(|component| component * 1000.0)
            });
            out.push(Tri { p });
        }
    }
}

fn read_vec3(json: &Value, bin: &[u8], index: u64) -> Option<Vec<[f64; 3]>> {
    let acc = json.get("accessors")?.get(index as usize)?;
    if acc.get("type").and_then(Value::as_str) != Some("VEC3")
        || acc.get("componentType") != Some(&Value::from(5126))
    {
        return None;
    }
    let count = acc.get("count").and_then(Value::as_u64)? as usize;
    let (offset, stride) = view_span(json, bin, acc, 12)?;
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let at = offset + index * stride;
        out.push([
            f32_at(bin, at)? as f64,
            f32_at(bin, at + 4)? as f64,
            f32_at(bin, at + 8)? as f64,
        ]);
    }
    Some(out)
}

fn read_indices(json: &Value, bin: &[u8], index: u64) -> Option<Vec<u32>> {
    let acc = json.get("accessors")?.get(index as usize)?;
    if acc.get("type").and_then(Value::as_str) != Some("SCALAR") {
        return None;
    }
    let size = match acc.get("componentType").and_then(Value::as_u64)? {
        5121 => 1,
        5123 => 2,
        5125 => 4,
        _ => return None,
    };
    let count = acc.get("count").and_then(Value::as_u64)? as usize;
    let (offset, stride) = view_span(json, bin, acc, size)?;
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let at = offset + index * stride;
        let value = match size {
            1 => *bin.get(at)? as u32,
            2 => u16::from_le_bytes(bin.get(at..at + 2)?.try_into().ok()?) as u32,
            _ => u32::from_le_bytes(bin.get(at..at + 4)?.try_into().ok()?),
        };
        out.push(value);
    }
    Some(out)
}

fn view_span(json: &Value, bin: &[u8], acc: &Value, packed: usize) -> Option<(usize, usize)> {
    let view = json
        .get("bufferViews")?
        .get(acc.get("bufferView").and_then(Value::as_u64)? as usize)?;
    if view.get("buffer").and_then(Value::as_u64).unwrap_or(0) != 0 {
        return None;
    }
    let base = view.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize
        + acc.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let stride = view
        .get("byteStride")
        .and_then(Value::as_u64)
        .map(|stride| stride as usize)
        .unwrap_or(packed);
    if stride < packed || base + packed > bin.len() {
        return None;
    }
    Some((base, stride))
}

fn f32_at(bin: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(bin.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    #[cfg(not(target_arch = "wasm32"))]
    use std::path::PathBuf;
    #[cfg(not(target_arch = "wasm32"))]
    use std::sync::Arc;

    use super::super::frame::Frame;
    use super::*;
    use crate::diagnostic::{Code, Lint};
    use crate::files::Files;

    fn here() -> Frame {
        Frame::of([0.0; 3], [0.0; 3])
    }

    fn cube() -> Obb {
        obb_of([-1.0; 3], [1.0; 3], &here())
    }

    /// The box from `min` to `max` as 12 triangles, each turning counterclockwise seen from
    /// outside.
    fn solid(min: [f64; 3], max: [f64; 3]) -> Vec<Tri> {
        let corner =
            |bits: usize| [0, 1, 2].map(|k| if bits >> k & 1 == 0 { min[k] } else { max[k] });
        let faces = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        faces
            .iter()
            .flat_map(|q| {
                [
                    Tri {
                        p: [corner(q[0]), corner(q[1]), corner(q[2])],
                    },
                    Tri {
                        p: [corner(q[0]), corner(q[2]), corner(q[3])],
                    },
                ]
            })
            .collect()
    }

    fn reversed(tris: &[Tri]) -> Vec<Tri> {
        tris.iter()
            .map(|tri| Tri {
                p: [tri.p[0], tri.p[2], tri.p[1]],
            })
            .collect()
    }

    /// A box with a box-shaped hollow in it.
    fn hollow(outer: ([f64; 3], [f64; 3]), inner: ([f64; 3], [f64; 3])) -> Vec<Tri> {
        let mut tris = solid(outer.0, outer.1);
        tris.extend(reversed(&solid(inner.0, inner.1)));
        tris
    }

    /// The depths a wall 0.3 mm into a 2 mm cube gives, square and turned, as native code
    /// computes them.
    const STRAIGHT_BITS: u64 = 4599075939470750515;
    const SLANTED_BITS: u64 = 4609277153775458239;

    #[test]
    fn the_fit_depth_of_a_wall_in_a_box_has_the_same_bits_on_every_target() {
        let wall = placed_mesh(&solid([0.7, -3.0, -3.0], [3.0, 3.0, 3.0]), &here());
        let Some(Reach::Depth(straight)) = reach(&cube(), &wall) else {
            panic!("the wall reaches into the box");
        };
        let turned = obb_of(
            [-1.0; 3],
            [1.0; 3],
            &Frame::of([0.3, 0.2, 0.1], [10.0, 20.0, 30.0]),
        );
        let Some(Reach::Depth(slanted)) = reach(&turned, &wall) else {
            panic!("the wall reaches into the turned box");
        };
        assert_eq!(
            (straight.to_bits(), slanted.to_bits()),
            (STRAIGHT_BITS, SLANTED_BITS),
            "{straight} {slanted}"
        );
        let filled = placed_mesh(&solid([-3.0; 3], [3.0; 3]), &here());
        assert_eq!(reach(&cube(), &filled), Some(Reach::Full));
    }

    #[test]
    fn the_fit_of_a_touching_face_is_clear() {
        let touch = placed_mesh(&solid([1.0, -3.0, -3.0], [3.0, 3.0, 3.0]), &here());
        assert_eq!(reach(&cube(), &touch), None);
        let graze = placed_mesh(&solid([0.96, -3.0, -3.0], [3.0, 3.0, 3.0]), &here());
        assert_eq!(reach(&cube(), &graze), None);
        let cut = placed_mesh(&solid([0.9, -3.0, -3.0], [3.0, 3.0, 3.0]), &here());
        assert!(matches!(reach(&cube(), &cut), Some(Reach::Depth(depth)) if shown(depth) == 0.1));
    }

    #[test]
    fn the_fit_winding_of_a_closed_box_has_the_same_answer_on_every_target() {
        let one = solid([-1.0; 3], [1.0; 3]);
        let mut twice = one.clone();
        twice.extend(one.clone());
        let inverted = reversed(&one);
        for tris in [&one, &twice, &inverted] {
            let mesh = placed_mesh(tris, &here());
            assert!(inside([0.0; 3], &mesh));
            assert!(inside([0.9, -0.9, 0.5], &mesh));
            assert!(!inside([3.0, 0.0, 0.0], &mesh));
            assert!(!inside([0.0, 1.1, 0.0], &mesh));
        }
        assert_eq!(open_edges(&one), 0);
        assert_eq!(open_edges(&twice), 0);
        assert_eq!(open_edges(&one[2..]), 4);
        let mut both = one.clone();
        both.extend(inverted);
        assert!(!encloses_nothing(&one));
        assert!(encloses_nothing(&both));
    }

    /// `groups` in mm, each a child node's mesh under a root `root`, written as a GLB whose
    /// accessors carry their bounds.
    fn glb_with_root(groups: &[Vec<Tri>], root: Value, extra_nodes: &[Value]) -> Vec<u8> {
        let mut bin = Vec::new();
        let mut accessors = Vec::new();
        let mut views = Vec::new();
        let mut meshes = Vec::new();
        for tris in groups {
            let mut min = [f64::INFINITY; 3];
            let mut max = [f64::NEG_INFINITY; 3];
            let pos_at = bin.len();
            for tri in tris {
                for point in tri.p {
                    for k in 0..3 {
                        let metres = (point[k] / 1000.0) as f32;
                        min[k] = min[k].min(f64::from(metres));
                        max[k] = max[k].max(f64::from(metres));
                        bin.extend(metres.to_le_bytes());
                    }
                }
            }
            let pos_len = bin.len() - pos_at;
            let idx_at = bin.len();
            let count = tris.len() * 3;
            for index in 0..count {
                bin.extend(u32::try_from(index).unwrap().to_le_bytes());
            }
            let view = views.len();
            views.push(
                serde_json::json!({ "buffer": 0, "byteOffset": pos_at, "byteLength": pos_len }),
            );
            views.push(
                serde_json::json!({ "buffer": 0, "byteOffset": idx_at, "byteLength": count * 4 }),
            );
            let acc = accessors.len();
            accessors.push(serde_json::json!({
                "bufferView": view, "componentType": 5126, "count": count, "type": "VEC3",
                "min": min, "max": max
            }));
            accessors.push(serde_json::json!({
                "bufferView": view + 1, "componentType": 5125, "count": count, "type": "SCALAR"
            }));
            meshes.push(serde_json::json!({
                "primitives": [{ "attributes": { "POSITION": acc }, "indices": acc + 1, "mode": 4 }]
            }));
        }
        let mut nodes = vec![root];
        for mesh in 0..groups.len() {
            nodes.push(serde_json::json!({ "mesh": mesh }));
        }
        nodes.extend(extra_nodes.iter().cloned());
        let json = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": nodes,
            "meshes": meshes,
            "accessors": accessors,
            "bufferViews": views,
            "buffers": [{ "byteLength": bin.len() }]
        });
        pack(&json, &bin)
    }

    /// A GLB of `json` and its binary chunk `bin`.
    fn pack(json: &Value, bin: &[u8]) -> Vec<u8> {
        let mut json_bytes = serde_json::to_vec(json).unwrap();
        while !json_bytes.len().is_multiple_of(4) {
            json_bytes.push(b' ');
        }
        let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(u32::try_from(total).unwrap().to_le_bytes());
        out.extend(u32::try_from(json_bytes.len()).unwrap().to_le_bytes());
        out.extend(b"JSON");
        out.extend(json_bytes);
        out.extend(u32::try_from(bin.len()).unwrap().to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(bin);
        out
    }

    /// The root glTF puts over the part frame, with the meshes `1..=count` under it.
    fn turn_root(count: usize) -> Value {
        serde_json::json!({ "rotation": TURN, "children": (1..=count).collect::<Vec<_>>() })
    }

    fn mesh_glb(groups: &[Vec<Tri>]) -> Vec<u8> {
        glb_with_root(groups, turn_root(groups.len()), &[])
    }

    /// A body box from `min` to `max` mm, as the overlap lint reads accessor bounds.
    fn body_glb(min: [f64; 3], max: [f64; 3]) -> Vec<u8> {
        let metres = |point: [f64; 3]| point.map(|component| component / 1000.0);
        let mut chunk = serde_json::to_vec(&serde_json::json!({
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [
                { "rotation": TURN, "children": [1] },
                { "mesh": 0 }
            ],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
            "accessors": [{
                "bufferView": 0,
                "componentType": 5126,
                "count": 1,
                "type": "VEC3",
                "min": metres(min),
                "max": metres(max)
            }],
            "bufferViews": [{ "buffer": 0, "byteLength": 12 }]
        }))
        .unwrap();
        while !chunk.len().is_multiple_of(4) {
            chunk.push(b' ');
        }
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(u32::try_from(20 + chunk.len()).unwrap().to_le_bytes());
        out.extend(u32::try_from(chunk.len()).unwrap().to_le_bytes());
        out.extend(b"JSON");
        out.extend(chunk);
        out
    }

    fn part(id: &str, extra: &str) -> String {
        format!(
            r#"{{ "format": 13, "part": "{id}", "version": "0.1.0", "title": "{id}", "license": "MIT OR Apache-2.0", {extra} }}"#
        )
    }

    /// Every fit, keepout and overlap line, as `code: message`.
    fn fit_lines(files: &Files, scene: &Path) -> Vec<String> {
        match crate::lint(files, scene) {
            Ok(found) => found
                .into_iter()
                .filter(|d| {
                    matches!(
                        d.code,
                        Code::Lint(Lint::Fit | Lint::Keepout | Lint::Overlap)
                    )
                })
                .map(|d| format!("{}: {}", d.code, d.message))
                .collect(),
            Err(err) => panic!("the scene did not read: {err:#?}"),
        }
    }

    const SUPPLY: &str = r#"{
        "format": 1,
        "pins": { "pos": [1], "neg": [2] },
        "params": { "voltage": { "unit": "V", "required": true, "sets": "/voltage" } },
        "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" } }
    }"#;

    /// A scene of `case`, a `fit: "mesh"` part, and `block`, both at the origin, with a supply
    /// off to the side. `block_glb` is the block's body.
    fn scene_of(case_glb: &[u8], block: &str, block_glb: Option<&[u8]>) -> Vec<String> {
        let scene = r#"{
            "format": 4,
            "parts": {
                "case": { "type": "case" },
                "block": { "type": "block" },
                "supply": { "type": "supply", "voltage": "5" }
            },
            "layout": {
                "case": { "at": [0, 0, 0] },
                "block": { "at": [0, 0, 0] },
                "supply": { "at": [500, 0, 0] }
            },
            "ground": "supply.neg"
        }"#;
        let mut files: Vec<(&str, Vec<u8>)> = vec![
            ("proj/scene.jsonc", scene.as_bytes().to_vec()),
            (
                "proj/parts/case/part.jsonc",
                part("case", r#""fit": "mesh""#).into_bytes(),
            ),
            ("proj/parts/case/case.glb", case_glb.to_vec()),
            ("proj/parts/block/part.jsonc", block.as_bytes().to_vec()),
            ("proj/parts/supply/part.jsonc", SUPPLY.as_bytes().to_vec()),
        ];
        if let Some(glb) = block_glb {
            files.push(("proj/parts/block/block.glb", glb.to_vec()));
        }
        fit_lines(&Files::memory(files), Path::new("proj/scene.jsonc"))
    }

    fn block() -> String {
        part("block", "")
    }

    #[test]
    fn a_cut_shows_its_depth_and_a_touch_or_a_graze_does_not() {
        let body = body_glb([0.0; 3], [10.0; 3]);
        let cut = |depth: f64| {
            let wall = solid([10.0 - depth, -5.0, -5.0], [20.0, 15.0, 15.0]);
            scene_of(&mesh_glb(&[wall]), &block(), Some(&body))
        };
        let line = |depth: &str| vec![format!("scene.fit: `block` cuts {depth} mm into `case`")];
        assert_eq!(cut(0.0), Vec::<String>::new());
        assert_eq!(cut(0.04), Vec::<String>::new());
        assert_eq!(cut(0.1), line("0.1"));
        assert_eq!(cut(0.3), line("0.3"));
        assert_eq!(cut(0.5), line("0.5"));
        assert_eq!(cut(2.5), line("2.5"));
    }

    #[test]
    fn a_thin_body_inside_the_case_warns() {
        let slab = mesh_glb(&[solid([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0])]);
        for thick in [0.05, 0.2, 0.8] {
            let body = body_glb([-15.0, -15.0, -thick / 2.0], [15.0, 15.0, thick / 2.0]);
            assert_eq!(
                scene_of(&slab, &block(), Some(&body)),
                vec!["scene.fit: `block` is inside `case`'s solid".to_string()],
                "{thick} mm"
            );
        }
    }

    #[test]
    fn a_keepout_is_checked_as_a_volume() {
        let room = part(
            "block",
            r#""keepouts": { "plug": { "box": [[0, 0, 0], [2.54, 50, 18]] } }"#,
        );
        let case =
            |min: [f64; 3], max: [f64; 3]| scene_of(&mesh_glb(&[solid(min, max)]), &room, None);
        let line = |what: &str| {
            vec![format!(
                "scene.keepout: `case` {what} `block`'s keepout `plug`"
            )]
        };
        assert_eq!(case([-5.0, -5.0, -5.0], [10.0, 60.0, 30.0]), line("fills"));
        assert_eq!(
            case([-5.0, -5.0, 0.1], [10.0, 60.0, 30.0]),
            line("reaches 17.9 mm into")
        );
        assert_eq!(
            case([-5.0, -5.0, -5.0], [1.5, 60.0, 30.0]),
            line("reaches 1.5 mm into")
        );
        assert_eq!(
            case([-5.0, 20.0, 9.0], [1.0, 30.0, 30.0]),
            line("reaches 1.0 mm into")
        );
        assert_eq!(
            case([-5.0, -5.0, -5.0], [0.0, 60.0, 30.0]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_slot_cut_from_both_sides_shows_the_deeper_side() {
        let body = body_glb([0.0, 0.0, 0.0], [1.6, 20.0, 20.0]);
        let walls = mesh_glb(&[
            solid([-5.0, -5.0, -5.0], [0.3, 25.0, 25.0]),
            solid([1.4, -5.0, -5.0], [6.0, 25.0, 25.0]),
        ]);
        assert_eq!(
            scene_of(&walls, &block(), Some(&body)),
            vec!["scene.fit: `block` cuts 0.3 mm into `case`".to_string()]
        );
        let past_middle = mesh_glb(&[
            solid([-5.0, -5.0, -5.0], [1.0, 25.0, 25.0]),
            solid([1.4, -5.0, -5.0], [6.0, 25.0, 25.0]),
        ]);
        assert_eq!(
            scene_of(&past_middle, &block(), Some(&body)),
            vec!["scene.fit: `block` cuts 1.0 mm into `case`".to_string()]
        );
    }

    #[test]
    fn a_keepout_crossed_at_both_ends_shows_how_far_each_end_reaches() {
        let room = part(
            "block",
            r#""keepouts": { "window": { "box": [[0, 0, 0], [40, 20, 10]] } }"#,
        );
        // Two strips of a plate run across the window's ends, and a boss on one strip stops
        // short of every face.
        let strips = mesh_glb(&[
            solid([-5.0, -5.0, 2.0], [5.0, 25.0, 4.0]),
            solid([35.0, -5.0, 2.0], [45.0, 25.0, 4.0]),
            solid([1.0, 5.0, 4.0], [4.0, 8.0, 4.5]),
        ]);
        assert_eq!(
            scene_of(&strips, &room, None),
            vec![
                "scene.keepout: `case` reaches 5.0 mm into `block`'s keepout `window`".to_string()
            ]
        );
    }

    #[test]
    fn a_part_in_a_printed_case_is_not_an_overlap() {
        let case = mesh_glb(&[hollow(
            ([-50.0, -50.0, -10.0], [50.0, 50.0, 30.0]),
            ([-48.0, -48.0, -8.0], [48.0, 48.0, 28.0]),
        )]);
        let body = body_glb([0.0; 3], [10.0; 3]);
        assert_eq!(scene_of(&case, &block(), Some(&body)), Vec::<String>::new());
        let wide = body_glb([0.0; 3], [48.3, 10.0, 10.0]);
        assert_eq!(
            scene_of(&case, &block(), Some(&wide)),
            vec!["scene.fit: `block` cuts 0.3 mm into `case`".to_string()]
        );
    }

    #[test]
    fn two_printed_parts_are_not_checked_body_to_body() {
        let floor = mesh_glb(&[solid([-50.0, -50.0, -5.0], [50.0, 50.0, 0.0])]);
        let printed = part("block", r#""fit": "mesh""#);
        let touching = mesh_glb(&[solid([-10.0, -10.0, 0.0], [10.0, 10.0, 20.0])]);
        assert_eq!(
            scene_of(&floor, &printed, Some(&touching)),
            Vec::<String>::new()
        );
        let sunk = mesh_glb(&[solid([-10.0, -10.0, -3.0], [10.0, 10.0, 20.0])]);
        assert_eq!(
            scene_of(&floor, &printed, Some(&sunk)),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_mesh_that_is_not_closed_warns_once() {
        let slab = solid([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0]);
        let body = body_glb([0.0; 3], [10.0, 10.0, 5.0]);
        let mut open = slab.clone();
        open.drain(2..4);
        let lines = scene_of(&mesh_glb(&[open]), &block(), Some(&body));
        let about_mesh: Vec<_> = lines
            .iter()
            .filter(|line| line.contains("mesh is open"))
            .collect();
        assert_eq!(about_mesh.len(), 1, "{lines:#?}");
        assert!(
            about_mesh[0].starts_with("scene.fit: `case`'s mesh is open at 4 edges"),
            "{lines:#?}"
        );

        let mut twice = slab.clone();
        twice.extend(slab.clone());
        assert_eq!(
            scene_of(&mesh_glb(&[twice]), &block(), Some(&body)),
            vec!["scene.fit: `block` is inside `case`'s solid".to_string()]
        );

        let mut both = slab.clone();
        both.extend(reversed(&slab));
        let lines = scene_of(&mesh_glb(&[both]), &block(), Some(&body));
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("encloses no volume"))
                .count(),
            1,
            "{lines:#?}"
        );
    }

    #[test]
    fn a_root_that_carries_more_than_the_turn_is_refused() {
        let slab = vec![solid([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0])];
        let body = body_glb([55.0, 0.0, 0.0], [65.0, 10.0, 5.0]);
        let refused = |glb: Vec<u8>, why: &str| {
            assert_eq!(
                scene_of(&glb, &block(), Some(&body)),
                vec![format!(
                    "scene.fit: `case`'s GLB {why}, so its fit is not checked"
                )]
            );
        };
        refused(
            glb_with_root(
                &slab,
                serde_json::json!({ "rotation": TURN, "translation": [0.02, 0.0, 0.0], "children": [1] }),
                &[],
            ),
            "root carries more than glTF's turn to +Y up",
        );
        refused(
            glb_with_root(&slab, serde_json::json!({ "children": [1] }), &[]),
            "root carries more than glTF's turn to +Y up",
        );
        refused(
            glb_with_root(
                &slab,
                serde_json::json!({ "rotation": TURN, "mesh": 0 }),
                &[],
            ),
            "root node holds a mesh",
        );
        let one = glb_with_root(&slab, turn_root(1), &[]);
        let (mut json, bin) = glb_parts(&one).expect("the GLB reads");
        json["scenes"][0]["nodes"] = serde_json::json!([0, 1]);
        let two = pack(&json, bin);
        refused(two, "has 2 root nodes, not one");

        // A child's own shift is the mesh's, so the slab moves onto the block.
        let shifted = glb_with_root(
            &slab,
            serde_json::json!({ "rotation": TURN, "children": [2] }),
            &[serde_json::json!({ "translation": [0.02, 0.0, 0.0], "children": [1] })],
        );
        assert_eq!(
            scene_of(&shifted, &block(), Some(&body)),
            vec!["scene.fit: `block` is inside `case`'s solid".to_string()]
        );
        let matrix = glb_with_root(
            &slab,
            serde_json::json!({
                "matrix": [1, 0, 0, 0, 0, 0, -1, 0, 0, 1, 0, 0, 0, 0, 0, 1],
                "children": [1]
            }),
            &[],
        );
        assert_eq!(
            scene_of(&matrix, &block(), Some(&body)),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_part_with_no_pins_is_not_a_missing_model() {
        let scene = r#"{
            "format": 1,
            "parts": {
                "bare": { "type": "bare" },
                "join": { "type": "join" },
                "supply": { "type": "supply", "voltage": "5" }
            },
            "layout": {
                "bare": { "at": [0, 0, 0] },
                "join": { "at": [20, 0, 0] },
                "supply": { "at": [40, 0, 0] }
            },
            "wires": [["join.a", "join.b"]],
            "ground": "supply.neg"
        }"#;
        let files = Files::memory([
            ("proj/scene.jsonc", scene.as_bytes().to_vec()),
            ("proj/parts/bare/part.jsonc", br#"{ "format": 1 }"#.to_vec()),
            (
                "proj/parts/join/part.jsonc",
                br#"{ "format": 1, "pins": { "a": [1], "b": [2] } }"#.to_vec(),
            ),
            ("proj/parts/supply/part.jsonc", SUPPLY.as_bytes().to_vec()),
        ]);
        let found = crate::lint(&files, Path::new("proj/scene.jsonc")).expect("it reads");
        let no_model: Vec<_> = found
            .iter()
            .filter(|d| d.code == Code::Lint(Lint::NoModel))
            .map(|d| d.message.clone())
            .collect();
        assert_eq!(no_model.len(), 1, "{found:#?}");
        assert!(no_model[0].contains("`join`"), "{no_model:#?}");
        assert!(!found.iter().any(|d| d.code == Code::Lint(Lint::MovingWire)));
    }

    #[test]
    fn a_wire_to_a_part_on_a_joint_names_the_joint() {
        let scene = r#"{
            "format": 5,
            "parts": { "servo": { "type": "test-servo" }, "arm": { "type": "test-arm" }, "link": { "type": "test-link" } },
            "layout": {
                "servo": { "at": [-26.67, 86, 0], "rotate": [0, 0, 30] },
                "arm": { "mount": "servo.horn" },
                "link": { "mount": "arm.tip", "rotate": [0, 0, -45] }
            },
            "wires": [["arm.A", "servo.SIGNAL"]],
            "ground": "servo.GND"
        }"#;
        let arm = r#"{
            "format": 13, "part": "test-arm", "version": "0.1.0", "title": "Test arm", "license": "MIT OR Apache-2.0",
            "pins": { "A": [1] },
            "mounts": { "tip": { "at": [0, 60, 3] } }
        }"#;
        let files = Files::memory([
            ("proj/scene.jsonc", scene.as_bytes().to_vec()),
            (
                "proj/parts/test-servo/part.jsonc",
                include_bytes!("../../tests/fixtures/mechanics/parts/test-servo/part.jsonc")
                    .to_vec(),
            ),
            (
                "proj/parts/test-servo/test-servo.glb",
                include_bytes!("../../tests/fixtures/mechanics/parts/test-servo/test-servo.glb")
                    .to_vec(),
            ),
            (
                "proj/parts/test-servo/test-servo.anchors.json",
                include_bytes!(
                    "../../tests/fixtures/mechanics/parts/test-servo/test-servo.anchors.json"
                )
                .to_vec(),
            ),
            ("proj/parts/test-arm/part.jsonc", arm.as_bytes().to_vec()),
            (
                "proj/parts/test-link/part.jsonc",
                include_bytes!("../../tests/fixtures/mechanics/parts/test-link/part.jsonc")
                    .to_vec(),
            ),
        ]);
        let found = crate::lint(&files, Path::new("proj/scene.jsonc")).expect("it reads");
        let wires: Vec<_> = found
            .iter()
            .filter(|d| d.code == Code::Lint(Lint::MovingWire))
            .collect();
        assert_eq!(wires.len(), 1, "{found:#?}");
        assert!(
            wires[0].message.contains("`arm.A`")
                && wires[0].message.contains("`servo.SIGNAL`")
                && wires[0].message.contains("`servo.horn`"),
            "{}",
            wires[0].message
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("the repo")
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn with_fields(id: &str, from: &str, fields: &str) -> (PathBuf, Arc<[u8]>) {
        let path = repo().join("parts").join(id).join("part.jsonc");
        let text = std::fs::read_to_string(&path).expect("the catalog part");
        assert_eq!(text.matches(from).count(), 1, "{id} has one {from}");
        (path, text.replacen(from, fields, 1).into_bytes().into())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn printed(glb: Vec<u8>) -> [(PathBuf, Arc<[u8]>); 2] {
        let case = part("case", r#""fit": "mesh""#);
        [
            (
                repo().join("parts/case/part.jsonc"),
                Arc::<[u8]>::from(case.into_bytes()),
            ),
            (repo().join("parts/case/case.glb"), Arc::<[u8]>::from(glb)),
        ]
    }

    /// Every lint line of a scene at `blocks/devkitc-wifi-ntp-clock/<name>`, which reads the
    /// catalog from disk, with `edits` over it.
    #[cfg(not(target_arch = "wasm32"))]
    fn lint_lines(name: &str, scene: String, edits: Vec<(PathBuf, Arc<[u8]>)>) -> Vec<String> {
        let path = repo().join("blocks/devkitc-wifi-ntp-clock").join(name);
        let mut files = vec![(path.clone(), Arc::<[u8]>::from(scene.into_bytes()))];
        files.extend(edits);
        match crate::lint(&Files::over_disk(files), &path) {
            Ok(found) => found
                .into_iter()
                .map(|d| format!("{}: {}", d.code, d.message))
                .collect(),
            Err(err) => panic!("the scene did not read: {err:#?}"),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_cable_of_a_mated_pair_is_left_out_whichever_side_mates() {
        let around = mesh_glb(&[solid([-300.0; 3], [300.0; 3])]);
        let scene = |layout: &str| {
            format!(
                r#"{{
                  "format": 4,
                  "parts": {{
                    "sock": {{ "type": "usb-b-socket" }},
                    "usb": {{ "type": "usb-cable-b" }},
                    "case": {{ "type": "case" }}
                  }},
                  "layout": {{ {layout}, "case": {{ "at": [0, 0, 0] }} }},
                  "ground": "sock.GND"
                }}"#
            )
        };
        for layout in [
            r#""sock": { "at": [0, 0, 0] }, "usb": { "mate": "sock" }"#,
            r#""usb": { "at": [0, 0, 0] }, "sock": { "mate": "usb" }"#,
        ] {
            let fit: Vec<String> =
                lint_lines("cable.jsonc", scene(layout), printed(around.clone()).into())
                    .into_iter()
                    .filter(|line| {
                        line.starts_with("scene.fit") || line.starts_with("scene.keepout")
                    })
                    .collect();
            assert_eq!(
                fit,
                vec!["scene.fit: `sock` is inside `case`'s solid".to_string()],
                "{layout}"
            );
        }
    }

    /// The matrix's mounts and the keepouts a case leaves clear: each header's long pins and
    /// their Dupont housings on the back, and the window in front of the LEDs.
    #[cfg(not(target_arch = "wasm32"))]
    const MATRIX: &str = r#""format": 13,
      "mounts": {
        "h1": { "at": [-66.0, -13.0, 4.14], "hole": 3.0 },
        "h2": { "at": [-66.0, 13.0, 4.14], "hole": 3.0 },
        "h3": { "at": [66.0, -13.0, 4.14], "hole": 3.0 },
        "h4": { "at": [66.0, 13.0, 4.14], "hole": 3.0 }
      },
      "keepouts": {
        "hdr_in_plug": { "box": [[64.77, -6.35, -18.0], [67.31, 6.35, 0.0]] },
        "hdr_out_plug": { "box": [[-67.31, -6.35, -18.0], [-64.77, 6.35, 0.0]] },
        "window": { "box": [[-64.0, -16.0, 12.14], [64.0, 16.0, 52.14]] }
      },"#;

    /// The Dupont housings under both of the DevKitC-1's headers.
    #[cfg(not(target_arch = "wasm32"))]
    const BOARD: &str = r#""format": 13,
      "keepouts": {
        "j1_plug": { "box": [[-12.7, -24.7425, -18.0], [-10.16, 31.1375, 0.0]] },
        "j3_plug": { "box": [[10.16, -24.7425, -18.0], [12.7, 31.1375, 0.0]] }
      },"#;

    /// The plug's boot in the cable's frame. The mate sits at z = 14.19 turned 90° about Y,
    /// so a mate-frame box [[-4, -5, -20], [4, 5, -2]] is this axis-aligned box. It is inside
    /// the opening and still reaches through the wall.
    #[cfg(not(target_arch = "wasm32"))]
    const USB: &str = r#""format": 13, "keepouts": { "plug": { "box": [[-19.6, -4.6, 10.59], [-2.4, 4.6, 17.79]] } },"#;

    /// Every lint line of the clock: the matrix on standoffs behind the window, the board behind
    /// the matrix's Dupont housings with the cable in its UART socket, and the case at `glb_name`.
    #[cfg(not(target_arch = "wasm32"))]
    fn clock(glb_name: &str, board_at: [f64; 3]) -> Vec<String> {
        let glb = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/mechanics/case")
                .join(glb_name),
        )
        .unwrap_or_else(|err| panic!("read {glb_name}: {err}"));
        let [x, y, z] = board_at;
        let scene = format!(
            r#"{{
              "format": 4,
              "parts": {{
                "matrix": {{ "type": "max7219-matrix-4in1" }},
                "board": {{
                  "type": "esp32s3-devkitc-1",
                  "app": "build/clock.ino.bin",
                  "partitions": "build/clock.ino.partitions.bin"
                }},
                "usb": {{ "type": "usb-cable-micro-b" }},
                "case": {{ "type": "case" }}
              }},
              "layout": {{
                "matrix": {{ "at": [0, 0, 14.64], "rotate": [180, 0, 0] }},
                "board": {{ "at": [{x}, {y}, {z}], "rotate": [180, 0, 90] }},
                "usb": {{ "mate": "board.j2" }},
                "case": {{ "at": [0, 0, 0] }}
              }},
              "nets": {{ "GND": "board.GND" }},
              "wires": [
                ["board.5V", "matrix.VCC"],
                ["board.GND", "matrix.GND"],
                ["board.GPIO11", "matrix.DIN"],
                ["board.GPIO10", "matrix.CS"],
                ["board.GPIO12", "matrix.CLK"]
              ]
            }}"#
        );
        let mut edits = vec![
            with_fields("max7219-matrix-4in1", "\"format\": 7,", MATRIX),
            with_fields("esp32s3-devkitc-1", "\"format\": 7,", BOARD),
            with_fields("usb-cable-micro-b", "\"format\": 10,", USB),
        ];
        edits.extend(printed(glb));
        lint_lines("mechanics.jsonc", scene, edits)
    }

    #[cfg(not(target_arch = "wasm32"))]
    const BOARD_AT: [f64; 3] = [-37.5675, 0.0, 43.1];

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_clock_case_fits_with_no_warning_at_all() {
        assert_eq!(clock("case.glb", BOARD_AT), Vec::<String>::new());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn each_broken_clock_case_warns_once() {
        let [x, y, z] = BOARD_AT;
        assert_eq!(
            (
                clock("case-through.glb", BOARD_AT),
                clock("case.glb", [x - 2.0, y, z]),
                clock("case-usb.glb", BOARD_AT),
                clock("case-window.glb", BOARD_AT),
            ),
            (
                vec!["scene.fit: `board` cuts 3.0 mm into `case`".to_string()],
                vec!["scene.fit: `board` cuts 1.5 mm into `case`".to_string()],
                vec![
                    "scene.keepout: `case` reaches 1.0 mm into `usb`'s keepout `plug`".to_string()
                ],
                vec![
                    "scene.keepout: `case` reaches 5.0 mm into `matrix`'s keepout `window`"
                        .to_string()
                ],
            )
        );
    }
}
