//! Whether a printed part's mesh fits the parts around it.
//!
//! A keepout and a body stay oriented boxes. Each box shrinks before the test, so a face that
//! only touches is a fit. The tests use
//! add, subtract, multiply, divide, compare and `sqrt`, which IEEE 754 rounds the same on every
//! target.

use serde_json::Value;

use super::footprint::{Aabb, Mat4};
use super::frame::Frame;

/// How far a keepout pulls back on each side, in mm, before a touching face counts as a hit.
const KEEPOUT_MM: f64 = 0.05;
/// How far a body box pulls back. The box is the mesh bounds, so it reaches past a solid
/// that only touches the case.
const BODY_MM: f64 = 0.5;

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

/// How far `mesh` reaches into `solid`, after the box shrinks. `None` when it only touches.
pub(super) fn depth_in_box(solid: &Obb, mesh: &Mesh) -> Option<f64> {
    let box_ = inset(solid, KEEPOUT_MM)?;
    cuts(&box_, mesh)
}

/// How far `body` cuts into the solid `mesh` encloses, after the box shrinks.
pub(super) fn depth_in_mesh(body: &Obb, mesh: &Mesh) -> Option<f64> {
    let box_ = inset(body, BODY_MM)?;
    if misses(&obb_bounds(&box_), &mesh.all) {
        return None;
    }
    if let Some(depth) = cuts(&box_, mesh) {
        return Some(depth);
    }
    if enclosed(box_.centre, mesh) {
        Some(centre_depth(box_.centre, mesh))
    } else {
        None
    }
}

/// `mm` to the nearest tenth, and at least a tenth when a hit is real but shallower than that.
pub(super) fn shown(mm: f64) -> f64 {
    let tenths = (mm * 10.0).round() / 10.0;
    if tenths < 0.1 { 0.1 } else { tenths }
}

fn inset(solid: &Obb, margin: f64) -> Option<Obb> {
    let half = solid.half.map(|extent| extent - margin);
    if half.iter().any(|extent| *extent <= 0.0) {
        None
    } else {
        Some(Obb { half, ..*solid })
    }
}

fn cuts(box_: &Obb, mesh: &Mesh) -> Option<f64> {
    let bounds = obb_bounds(box_);
    if misses(&bounds, &mesh.all) {
        return None;
    }
    let mut best: f64 = 0.0;
    let mut hit = false;
    for (tri, bound) in mesh.tris.iter().zip(&mesh.bound) {
        if misses(&bounds, bound) {
            continue;
        }
        if let Some(depth) = penetration(box_, tri) {
            hit = true;
            best = best.max(depth);
        }
    }
    hit.then_some(best)
}

/// Separating axes of a box and a triangle. `None` when an axis separates them.
fn penetration(box_: &Obb, tri: &Tri) -> Option<f64> {
    let e0 = sub(tri.p[1], tri.p[0]);
    let e1 = sub(tri.p[2], tri.p[1]);
    let e2 = sub(tri.p[0], tri.p[2]);
    let normal = cross(e0, sub(tri.p[2], tri.p[0]));
    let mut depth = None;
    for axis in box_.axis {
        if !keep(&mut depth, overlap_on(box_, tri, axis)) {
            return None;
        }
    }
    if !keep(&mut depth, overlap_on(box_, tri, normal)) {
        return None;
    }
    for axis in box_.axis {
        for edge in [e0, e1, e2] {
            if !keep(&mut depth, overlap_on(box_, tri, cross(axis, edge))) {
                return None;
            }
        }
    }
    depth
}

/// `false` when `overlap` is a separation. A degenerate axis is not one.
fn keep(depth: &mut Option<f64>, overlap: Option<f64>) -> bool {
    match overlap {
        None => true,
        Some(overlap) if overlap <= 1e-9 => false,
        Some(overlap) => {
            *depth = Some(match *depth {
                Some(so_far) => so_far.min(overlap),
                None => overlap,
            });
            true
        }
    }
}

/// Overlap along `axis`, in mm. `None` when `axis` is too short to be a direction.
fn overlap_on(box_: &Obb, tri: &Tri, axis: [f64; 3]) -> Option<f64> {
    let len2 = dot(axis, axis);
    if len2 <= 1e-18 {
        return None;
    }
    let len = len2.sqrt();
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for point in tri.p {
        let projected = dot(point, axis);
        low = low.min(projected);
        high = high.max(projected);
    }
    let tri_half = (high - low) * 0.5;
    let tri_mid = (high + low) * 0.5;
    let box_mid = dot(box_.centre, axis);
    let box_rad: f64 = (0..3)
        .map(|index| dot(box_.axis[index], axis).abs() * box_.half[index])
        .sum();
    let dist = (box_mid - tri_mid).abs();
    Some((box_rad + tri_half - dist) / len)
}

fn enclosed(point: [f64; 3], mesh: &Mesh) -> bool {
    let mut votes = 0;
    for dir in ray_dirs() {
        let mut hits = 0;
        for (tri, bound) in mesh.tris.iter().zip(&mesh.bound) {
            if slab(point, dir, bound) && ray_t(point, dir, tri).is_some() {
                hits += 1;
            }
        }
        if hits % 2 == 1 {
            votes += 1;
        }
    }
    votes >= 2
}

fn centre_depth(point: [f64; 3], mesh: &Mesh) -> f64 {
    let mut near = f64::INFINITY;
    for dir in ray_dirs() {
        for (tri, bound) in mesh.tris.iter().zip(&mesh.bound) {
            if !slab(point, dir, bound) {
                continue;
            }
            if let Some(distance) = ray_t(point, dir, tri) {
                near = near.min(distance);
            }
        }
    }
    if near.is_finite() { near } else { BODY_MM }
}

fn ray_dirs() -> [[f64; 3]; 3] {
    // Unequal components, so a ray through a box centre misses the diagonals of its faces.
    let raw: [[f64; 3]; 3] = [[3.0, 0.4, 0.9], [0.5, 3.0, 0.8], [0.7, 0.3, 3.0]];
    raw.map(|dir| {
        let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
        dir.map(|component| component / len)
    })
}

fn ray_t(origin: [f64; 3], dir: [f64; 3], tri: &Tri) -> Option<f64> {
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
    (distance > 1e-8).then_some(distance)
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
/// The root node's turn is glTF's conversion to Y-up. The vertex numbers stay in the part
/// frame, so that turn is not applied. A child node's own transform is.
pub(super) fn mesh_triangles(glb: &[u8]) -> Vec<Tri> {
    let Some((json, bin)) = glb_parts(glb) else {
        return Vec::new();
    };
    let Some(nodes) = json.get("nodes").and_then(Value::as_array) else {
        return Vec::new();
    };
    let scene = json.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
    let Some(root) = json
        .get("scenes")
        .and_then(|scenes| scenes.get(scene))
        .and_then(|scene| scene.get("nodes"))
        .and_then(|nodes| nodes.get(0))
        .and_then(Value::as_u64)
        .map(|index| index as usize)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = vec![(root, Mat4::IDENTITY, true, 0usize)];
    let mut ancestors = Vec::new();
    let mut visits = 0;
    while let Some((index, parent, skip_turn, depth)) = stack.pop() {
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
        let local = if skip_turn {
            Mat4::IDENTITY
        } else {
            Mat4::from_gltf_node(node)
        };
        let world = parent.mul(&local);
        if let Some(mesh) = node.get("mesh").and_then(Value::as_u64) {
            emit_mesh(&json, bin, mesh, &world, &mut out);
        }
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children.iter().rev() {
                if let Some(child) = child.as_u64() {
                    stack.push((child as usize, world, false, depth + 1));
                }
            }
        }
    }
    out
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

    fn axes() -> [[f64; 3]; 3] {
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    }

    fn cube() -> Obb {
        Obb {
            centre: [0.0; 3],
            axis: axes(),
            half: [1.0; 3],
        }
    }

    #[test]
    fn the_fit_depth_of_a_triangle_in_a_box_has_the_same_bits_on_every_target() {
        let tri = Tri {
            p: [[0.5, 0.0, 0.0], [0.5, 0.2, 0.0], [0.5, 0.0, 0.2]],
        };
        let depth = penetration(&cube(), &tri).expect("the triangle sits in the box");
        assert_eq!(depth.to_bits(), 0.5f64.to_bits(), "{depth}");
    }

    #[test]
    fn the_fit_of_a_touching_face_is_clear() {
        let face = Tri {
            p: [[1.0, -0.5, -0.5], [1.0, 0.5, -0.5], [1.0, 0.0, 0.5]],
        };
        let mesh = placed_mesh(&[face], &Frame::of([0.0; 3], [0.0; 3]));
        assert!(depth_in_box(&cube(), &mesh).is_none());
        let buried = Tri {
            p: [[0.5, -0.2, -0.2], [0.5, 0.2, -0.2], [0.5, 0.0, 0.2]],
        };
        let mesh = placed_mesh(&[buried], &Frame::of([0.0; 3], [0.0; 3]));
        assert!(depth_in_box(&cube(), &mesh).is_some());
    }

    #[test]
    fn the_fit_parity_of_a_closed_box_has_the_same_answer_on_every_target() {
        let p = [
            [-1.0, -1.0, -1.0],
            [1.0, -1.0, -1.0],
            [1.0, 1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [1.0, 1.0, 1.0],
            [-1.0, 1.0, 1.0],
        ];
        let quads = [
            [0, 1, 2, 3],
            [4, 7, 6, 5],
            [0, 4, 5, 1],
            [1, 5, 6, 2],
            [2, 6, 7, 3],
            [3, 7, 4, 0],
        ];
        let mut tris = Vec::new();
        for face in quads {
            tris.push(Tri {
                p: [p[face[0]], p[face[1]], p[face[2]]],
            });
            tris.push(Tri {
                p: [p[face[0]], p[face[2]], p[face[3]]],
            });
        }
        let mesh = placed_mesh(&tris, &Frame::of([0.0; 3], [0.0; 3]));
        assert!(enclosed([0.0; 3], &mesh));
        assert!(!enclosed([3.0, 0.0, 0.0], &mesh));
    }

    fn json_glb(json: &Value) -> Vec<u8> {
        let mut chunk = serde_json::to_vec(json).unwrap();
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

    /// `tris` in mm, written as a GLB whose root carries glTF's Y-up turn.
    fn mesh_glb(tris: &[Tri]) -> Vec<u8> {
        let mut pos = Vec::new();
        let mut idx = Vec::new();
        for (n, tri) in tris.iter().enumerate() {
            for point in tri.p {
                for component in point {
                    pos.extend(((component / 1000.0) as f32).to_le_bytes());
                }
            }
            let base = u16::try_from(n * 3).unwrap();
            for offset in 0..3 {
                idx.extend((base + offset).to_le_bytes());
            }
        }
        let pos_len = pos.len();
        let mut bin = pos;
        bin.extend(idx);
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let count = tris.len() * 3;
        let json = serde_json::json!({
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{
                "rotation": [-0.7071067811865475, 0.0, 0.0, 0.7071067811865475],
                "mesh": 0
            }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1, "mode": 4 }] }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": count, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5123, "count": count, "type": "SCALAR" }
            ],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": pos_len, "byteStride": 12 },
                { "buffer": 0, "byteOffset": pos_len, "byteLength": count * 2 }
            ],
            "buffers": [{ "byteLength": pos_len + count * 2 }]
        });
        let mut json_bytes = serde_json::to_vec(&json).unwrap();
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

    /// A body box from `min` to `max` mm, as the overlap lint reads accessor bounds.
    fn body_glb(min: [f64; 3], max: [f64; 3]) -> Vec<u8> {
        let metres = |point: [f64; 3]| point.map(|component| component / 1000.0);
        json_glb(&serde_json::json!({
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [
                { "rotation": [-0.7071067811865475, 0.0, 0.0, 0.7071067811865475], "children": [1] },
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
    }

    fn part(id: &str, extra: &str) -> String {
        format!(
            r#"{{ "format": 13, "part": "{id}", "version": "0.1.0", "title": "{id}", "license": "MIT OR Apache-2.0", {extra} }}"#
        )
    }

    fn fit_lines(files: &Files) -> Vec<String> {
        match crate::lint(files, Path::new("proj/scene.jsonc")) {
            Ok(found) => found
                .into_iter()
                .filter(|d| matches!(d.code, Code::Lint(Lint::Fit | Lint::Keepout)))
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

    fn scene_of(case_glb: &[u8], block: &str, block_glb: Option<&[u8]>) -> Files {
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
                "supply": { "at": [200, 0, 0] }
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
        Files::memory(files)
    }

    #[test]
    fn a_body_inside_the_mesh_warns_once_and_a_touch_does_not() {
        let inside = Tri {
            p: [[5.0, 5.0, 5.0], [5.0, 6.0, 5.0], [5.0, 5.0, 6.0]],
        };
        let block = part("block", r#""pins": { "A": [1] }"#);
        let lines = fit_lines(&scene_of(
            &mesh_glb(&[inside]),
            &block,
            Some(&body_glb([0.0, 0.0, 0.0], [10.0, 10.0, 10.0])),
        ));
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert!(
            lines[0].starts_with("scene.fit:")
                && lines[0].contains("`block`")
                && lines[0].contains("`case`"),
            "{lines:#?}"
        );

        let touch = Tri {
            p: [[10.0, 4.0, 4.0], [10.0, 6.0, 4.0], [10.0, 5.0, 6.0]],
        };
        let lines = fit_lines(&scene_of(
            &mesh_glb(&[touch]),
            &block,
            Some(&body_glb([0.0, 0.0, 0.0], [10.0, 10.0, 10.0])),
        ));
        assert!(lines.is_empty(), "{lines:#?}");
    }

    #[test]
    fn a_mesh_in_a_keepout_names_the_keepout() {
        let tri = Tri {
            p: [[5.0, 5.0, 5.0], [5.0, 6.0, 5.0], [5.0, 5.0, 6.0]],
        };
        let block = part(
            "block",
            r#""keepouts": { "hole": { "box": [[0, 0, 0], [10, 10, 10]] } }"#,
        );
        let lines = fit_lines(&scene_of(&mesh_glb(&[tri]), &block, None));
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert!(
            lines[0].starts_with("scene.keepout:")
                && lines[0].contains("`block`")
                && lines[0].contains("`hole`"),
            "{lines:#?}"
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
    const MATRIX: &str = r#""format": 13,
      "mounts": {
        "h1": { "at": [-66.0, -13.0, 4.14], "hole": 3.0 },
        "h2": { "at": [-66.0, 13.0, 4.14], "hole": 3.0 },
        "h3": { "at": [66.0, -13.0, 4.14], "hole": 3.0 },
        "h4": { "at": [66.0, 13.0, 4.14], "hole": 3.0 }
      },
      "keepouts": {
        "hdr_in_plug": { "box": [[64.77, -6.35, 6.68], [67.31, 6.35, 24.68]] },
        "hdr_out_plug": { "box": [[-67.31, -6.35, 6.68], [-64.77, 6.35, 24.68]] },
        "window": { "box": [[-64.0, -16.0, 12.14], [64.0, 16.0, 52.14]] }
      },"#;

    #[cfg(not(target_arch = "wasm32"))]
    const BOARD: &str = r#""format": 13,
      "keepouts": {
        "j1_plug": { "box": [[-12.7, -24.7425, -18.0], [-10.16, 31.1375, 0.0]] }
      },"#;

    /// The plug's boot in the cable's frame. The mate sits at z = 14.19 turned 90° about Y,
    /// so a mate-frame box [[-4, -5, -20], [4, 5, -2]] is this axis-aligned box. It is inside
    /// the opening and still reaches through the wall.
    #[cfg(not(target_arch = "wasm32"))]
    const USB: &str = r#""format": 13, "keepouts": { "plug": { "box": [[-19.6, -4.6, 10.59], [-2.4, 4.6, 17.79]] } },"#;

    #[cfg(not(target_arch = "wasm32"))]
    const CASE: &str = r#"{
      "format": 13, "part": "case", "version": "0.1.0", "title": "Clock case", "license": "MIT OR Apache-2.0",
      "fit": "mesh"
    }"#;

    #[cfg(not(target_arch = "wasm32"))]
    fn clock_fit(glb_name: &str, at: [f64; 3]) -> Vec<String> {
        let glb = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/mechanics/case")
                .join(glb_name),
        )
        .unwrap_or_else(|err| panic!("read {glb_name}: {err}"));
        let scene = repo().join("blocks/devkitc-wifi-ntp-clock/mechanics.jsonc");
        let text = format!(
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
                "matrix": {{ "at": [0, 0, 27.0], "rotate": [180, 0, 0] }},
                "board": {{ "at": [{}, {}, {}], "rotate": [180, 0, 90] }},
                "usb": {{ "mate": "board.j2" }},
                "case": {{ "at": [0, 0, 0] }}
              }},
              "nets": {{ "GND": "board.GND" }}
            }}"#,
            at[0], at[1], at[2]
        );
        let files = Files::over_disk([
            (scene.clone(), Arc::<[u8]>::from(text.into_bytes())),
            with_fields("max7219-matrix-4in1", "\"format\": 7,", MATRIX),
            with_fields("esp32s3-devkitc-1", "\"format\": 7,", BOARD),
            with_fields("usb-cable-micro-b", "\"format\": 10,", USB),
            (
                repo().join("parts/case/part.jsonc"),
                Arc::<[u8]>::from(CASE.as_bytes()),
            ),
            (repo().join("parts/case/case.glb"), Arc::<[u8]>::from(glb)),
        ]);
        match crate::lint(&files, &scene) {
            Ok(found) => found
                .into_iter()
                .filter(|d| matches!(d.code, Code::Lint(Lint::Fit | Lint::Keepout)))
                .map(|d| format!("{}: {}", d.code, d.message))
                .collect(),
            Err(err) => panic!("the clock scene did not read: {err:#?}"),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_clock_case_fits_and_each_broken_copy_warns_once() {
        let clean = clock_fit("case.glb", [-37.5675, 0.0, 35.4]);
        let rail = clock_fit("case-rail.glb", [-37.5675, 0.0, 35.4]);
        let moved = clock_fit("case.glb", [-37.5675, 0.0, 37.4]);
        let usb = clock_fit("case-usb.glb", [-37.5675, 0.0, 35.4]);
        let window = clock_fit("case-window.glb", [-37.5675, 0.0, 35.4]);
        assert_eq!(
            (clean, rail, moved, usb, window),
            (
                vec![],
                vec!["scene.fit: `board` cuts 1.4 mm into `case`".to_string()],
                vec![
                    "scene.keepout: `case` reaches 1.5 mm into `board`'s keepout `j1_plug`"
                        .to_string()
                ],
                vec![
                    "scene.keepout: `case` reaches 0.9 mm into `usb`'s keepout `plug`".to_string()
                ],
                vec![
                    "scene.keepout: `case` reaches 4.9 mm into `matrix`'s keepout `window`"
                        .to_string()
                ],
            )
        );
    }
}
