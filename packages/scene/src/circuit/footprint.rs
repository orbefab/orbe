//! Body footprints read once from each part's published `<id>.glb` and `<id>.anchors.json`,
//! composed through each part's `layout` into the scene's frame (mm, +Z up).
//!
//! Every published part ships its GLB, whose JSON chunk gives each mesh primitive's `POSITION`
//! accessor bounds in metres under the single root node carrying glTF's -90 degree turn about X.
//! Excluding leg lead meshes (and socket solder tails) leaves the body above the seating plane.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::Circuit;
use super::frame::Frame;
use super::view::{Placement, placement};
use crate::model::Part;
use crate::source::FileId;

/// An axis-aligned bounding box in millimetres.
#[derive(Clone, Copy, Debug)]
pub(super) struct Aabb {
    pub(super) min: [f64; 3],
    pub(super) max: [f64; 3],
}

impl Aabb {
    /// Enclosing box after applying `m` to every corner of `self`.
    pub(super) fn transform(&self, m: &Mat4) -> Aabb {
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for xi in [self.min[0], self.max[0]] {
            for yi in [self.min[1], self.max[1]] {
                for zi in [self.min[2], self.max[2]] {
                    let p = m.apply([xi, yi, zi]);
                    for k in 0..3 {
                        min[k] = min[k].min(p[k]);
                        max[k] = max[k].max(p[k]);
                    }
                }
            }
        }
        Aabb { min, max }
    }

    /// Overlap along X, Y and Z. Positive on all three axes means the two boxes intersect.
    pub(super) fn overlap(&self, other: &Aabb) -> [f64; 3] {
        [0, 1, 2].map(|k| self.max[k].min(other.max[k]) - self.min[k].max(other.min[k]))
    }

    /// The box enclosing all `boxes`, or `None` when empty.
    pub(super) fn union_all(boxes: &[Aabb]) -> Option<Aabb> {
        let mut iter = boxes.iter();
        let mut out = *iter.next()?;
        for b in iter {
            for k in 0..3 {
                out.min[k] = out.min[k].min(b.min[k]);
                out.max[k] = out.max[k].max(b.max[k]);
            }
        }
        Some(out)
    }
}

/// Column-major 4x4 affine transform.
#[derive(Clone, Copy, Debug)]
pub(super) struct Mat4([f64; 16]);

impl Mat4 {
    pub(super) const IDENTITY: Mat4 = Mat4([
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ]);

    pub(super) fn mul(&self, rhs: &Mat4) -> Mat4 {
        let mut out = [0.0; 16];
        for col in 0..4 {
            for row in 0..4 {
                out[col * 4 + row] = (0..4)
                    .map(|k| self.0[k * 4 + row] * rhs.0[col * 4 + k])
                    .sum();
            }
        }
        Mat4(out)
    }

    /// Column `k`: the X, Y and Z axes for 0 to 2, the shift for 3.
    pub(super) fn column(&self, k: usize) -> [f64; 3] {
        [self.0[k * 4], self.0[k * 4 + 1], self.0[k * 4 + 2]]
    }

    pub(super) fn apply(&self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let m = &self.0;
        [
            m[0] * x + m[4] * y + m[8] * z + m[12],
            m[1] * x + m[5] * y + m[9] * z + m[13],
            m[2] * x + m[6] * y + m[10] * z + m[14],
        ]
    }

    /// Rigid transform for a layout `Placement`: rotate about fixed X, then Y, then Z, then shift.
    pub(super) fn from_placement(p: Placement) -> Mat4 {
        let r = rotation_matrix(p.rotate);
        Mat4([
            r[0][0], r[1][0], r[2][0], 0.0, //
            r[0][1], r[1][1], r[2][1], 0.0, //
            r[0][2], r[1][2], r[2][2], 0.0, //
            p.at[0], p.at[1], p.at[2], 1.0,
        ])
    }

    /// Inverse of [`Mat4::from_placement`]: maps world points into `p`'s local frame.
    pub(super) fn inverse_placement(p: Placement) -> Mat4 {
        let r = rotation_matrix(p.rotate);
        // R^T * (-t)
        let tx = -(r[0][0] * p.at[0] + r[1][0] * p.at[1] + r[2][0] * p.at[2]);
        let ty = -(r[0][1] * p.at[0] + r[1][1] * p.at[1] + r[2][1] * p.at[2]);
        let tz = -(r[0][2] * p.at[0] + r[1][2] * p.at[1] + r[2][2] * p.at[2]);
        Mat4([
            r[0][0], r[0][1], r[0][2], 0.0, //
            r[1][0], r[1][1], r[1][2], 0.0, //
            r[2][0], r[2][1], r[2][2], 0.0, //
            tx, ty, tz, 1.0,
        ])
    }

    /// A glTF node's local transform (`matrix`, else `T * R * S`).
    pub(super) fn from_gltf_node(node: &Value) -> Mat4 {
        if let Some(items) = node.get("matrix").and_then(Value::as_array)
            && items.len() == 16
            && let Some(vals) = items.iter().map(Value::as_f64).collect::<Option<Vec<_>>>()
            && let Ok(arr) = vals.try_into()
        {
            return Mat4(arr);
        }
        let [tx, ty, tz] = three(&node["translation"]).unwrap_or([0.0; 3]);
        let [qx, qy, qz, qw] = four(&node["rotation"]).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let [sx, sy, sz] = three(&node["scale"]).unwrap_or([1.0; 3]);
        let (x2, y2, z2) = (qx + qx, qy + qy, qz + qz);
        let (xx, xy, xz) = (qx * x2, qx * y2, qx * z2);
        let (yy, yz, zz) = (qy * y2, qy * z2, qz * z2);
        let (wx, wy, wz) = (qw * x2, qw * y2, qw * z2);
        Mat4([
            (1.0 - (yy + zz)) * sx,
            (xy + wz) * sx,
            (xz - wy) * sx,
            0.0,
            (xy - wz) * sy,
            (1.0 - (xx + zz)) * sy,
            (yz + wx) * sy,
            0.0,
            (xz + wy) * sz,
            (yz - wx) * sz,
            (1.0 - (xx + yy)) * sz,
            0.0,
            tx,
            ty,
            tz,
            1.0,
        ])
    }
}

fn rotation_matrix([rx, ry, rz]: [f64; 3]) -> [[f64; 3]; 3] {
    let (sx, cx) = libm::sincos(rx.to_radians());
    let (sy, cy) = libm::sincos(ry.to_radians());
    let (sz, cz) = libm::sincos(rz.to_radians());
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}

pub(super) fn three(value: &Value) -> Option<[f64; 3]> {
    let items = value.as_array()?;
    match items[..] {
        [ref x, ref y, ref z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

pub(super) fn four(value: &Value) -> Option<[f64; 4]> {
    let items = value.as_array()?;
    match items[..] {
        [ref x, ref y, ref z, ref w] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?, w.as_f64()?]),
        _ => None,
    }
}

/// A GLB's JSON chunk.
fn glb_json(glb: &[u8]) -> Option<Value> {
    if glb.len() < 20 || &glb[..4] != b"glTF" || &glb[16..20] != b"JSON" {
        return None;
    }
    let len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
    serde_json::from_slice::<Value>(glb.get(20..20 + len)?).ok()
}

/// Calls `visit` with each node under the scene's root node and the node's matrix in the part
/// frame, in metres. The root carries glTF's turn to +Y up, so the walk starts at its children.
fn walk(json: &Value, mut visit: impl FnMut(&Value, &Mat4)) {
    let Some(nodes) = json.get("nodes").and_then(Value::as_array) else {
        return;
    };
    let scene_idx = json.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
    let Some(root_idx) = json
        .get("scenes")
        .and_then(|s| s.get(scene_idx))
        .and_then(|s| s.get("nodes"))
        .and_then(|n| n.get(0))
        .and_then(Value::as_u64)
        .map(|i| i as usize)
    else {
        return;
    };
    let Some(root) = nodes.get(root_idx) else {
        return;
    };
    // Each entry is a node, its parent's matrix and how many ancestors it has. glTF nodes form
    // trees, so a node that is its own ancestor is skipped, and a walk that visits more nodes
    // than the file has, through nodes shared by two parents, stops there.
    let mut stack: Vec<(usize, Mat4, usize)> = root
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_u64().map(|i| (i as usize, Mat4::IDENTITY, 1)))
        .collect();
    let mut ancestors = vec![root_idx];
    let mut visits = 0;

    while let Some((idx, parent_m, depth)) = stack.pop() {
        ancestors.truncate(depth);
        if ancestors.contains(&idx) {
            continue;
        }
        let Some(node) = nodes.get(idx) else {
            continue;
        };
        visits += 1;
        if visits > nodes.len() {
            break;
        }
        ancestors.push(idx);
        let world = parent_m.mul(&Mat4::from_gltf_node(node));
        visit(node, &world);
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children {
                if let Some(c) = child.as_u64() {
                    stack.push((c as usize, world, depth + 1));
                }
            }
        }
    }
}

/// One body primitive's `POSITION` bounds in its node's frame, in metres, with the node's matrix in
/// the part frame.
#[derive(Clone, Copy)]
pub(super) struct NodeBox {
    pub(super) min: [f64; 3],
    pub(super) max: [f64; 3],
    pub(super) node: Mat4,
}

/// Calls `visit` with each body node's matrix in the part frame and its primitives' `POSITION`
/// bounds in the node's frame, both in metres. Leaves out `leg` anchor `node` meshes (the leads
/// below the body) and `socket` anchor `also` meshes (solder tails under a board), while keeping
/// header housings and body meshes.
fn body_meshes(
    json: &Value,
    anchors: &[Value],
    mut visit: impl FnMut(&Mat4, &[([f64; 3], [f64; 3])]),
) {
    let meshes = json
        .get("meshes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let accessors = json
        .get("accessors")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut skip: BTreeSet<&str> = BTreeSet::new();
    for anchor in anchors {
        match anchor.get("kind").and_then(Value::as_str) {
            Some("leg") => {
                if let Some(name) = anchor.get("node").and_then(Value::as_str) {
                    skip.insert(name);
                }
            }
            Some("socket") => {
                for also in anchor
                    .get("also")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(name) = also.as_str() {
                        skip.insert(name);
                    }
                }
            }
            _ => {}
        }
    }

    walk(json, |node, world| {
        let skipped = node
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| skip.contains(name));
        let Some(mesh_idx) = node
            .get("mesh")
            .and_then(Value::as_u64)
            .filter(|_| !skipped)
        else {
            return;
        };
        let mut bounds = Vec::new();
        if let Some(prims) = meshes
            .get(mesh_idx as usize)
            .and_then(|m| m.get("primitives"))
            .and_then(Value::as_array)
        {
            for prim in prims {
                let Some(pos_idx) = prim
                    .get("attributes")
                    .and_then(|a| a.get("POSITION"))
                    .and_then(Value::as_u64)
                else {
                    continue;
                };
                let Some(acc) = accessors.get(pos_idx as usize) else {
                    continue;
                };
                if let (Some(lo), Some(hi)) = (three(&acc["min"]), three(&acc["max"])) {
                    bounds.push((lo, hi));
                }
            }
        }
        visit(world, &bounds);
    });
}

/// Body boxes of one GLB in its part frame (mm, +Z up), one per node, read from the JSON chunk's
/// `POSITION` accessors, as [`body_meshes`] picks them.
fn glb_body_boxes(glb: &[u8], anchors: &[Value]) -> Vec<Aabb> {
    let Some(json) = glb_json(glb) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    body_meshes(&json, anchors, |world, prims| {
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for (lo, hi) in prims {
            for xi in [lo[0], hi[0]] {
                for yi in [lo[1], hi[1]] {
                    for zi in [lo[2], hi[2]] {
                        let p = world.apply([xi, yi, zi]);
                        for k in 0..3 {
                            let mm = p[k] * 1000.0;
                            min[k] = min[k].min(mm);
                            max[k] = max[k].max(mm);
                        }
                    }
                }
            }
        }
        if !prims.is_empty() {
            out.push(Aabb { min, max });
        }
    });
    out
}

/// Each body primitive of one GLB with its node's matrix, as [`body_meshes`] picks them.
fn glb_node_boxes(glb: &[u8], anchors: &[Value]) -> Vec<NodeBox> {
    let Some(json) = glb_json(glb) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    body_meshes(&json, anchors, |world, prims| {
        for &(min, max) in prims {
            out.push(NodeBox {
                min,
                max,
                node: *world,
            });
        }
    });
    out
}

/// Each named node's frame in its part's frame, in mm, from a GLB's JSON chunk. A name two
/// nodes share gives the first the walk meets.
pub(super) fn glb_nodes(glb: &[u8]) -> BTreeMap<String, Frame> {
    let mut frames = BTreeMap::new();
    if let Some(json) = glb_json(glb) {
        walk(&json, |node, world| {
            if let Some(name) = node.get("name").and_then(Value::as_str) {
                let m = &world.0;
                frames.entry(name.to_string()).or_insert(Frame {
                    turn: [0, 1, 2].map(|r| [0, 1, 2].map(|c| m[c * 4 + r])),
                    at: [0, 1, 2].map(|r| m[12 + r] * 1000.0),
                });
            }
        });
    }
    frames
}

/// Cached local body boxes per part file, so each part's GLB is read at most once.
#[derive(Default)]
pub(super) struct BoxCache {
    by_file: BTreeMap<FileId, Vec<Aabb>>,
    nodes: BTreeMap<FileId, Vec<NodeBox>>,
}

impl Circuit<'_> {
    pub(super) fn glb_bytes(&self, part: &Part) -> Option<Vec<u8>> {
        self.model_file(part, "glb")
    }

    /// `<id>.<ending>` beside the part file, or the same file of a part handed in.
    pub(super) fn model_file(&self, part: &Part, ending: &str) -> Option<Vec<u8>> {
        let (id, beside) = part.model_id();
        let rel = format!("{id}.{ending}");
        let file = &self.project.sources.file(part.file).path;
        if let Some(folder) = file.parent() {
            let path = folder.join(&rel);
            let home = self.project.home(folder);
            if let Ok(Some(bytes)) = self.project.files.read_inside(&path, &home) {
                return Some(bytes);
            }
        }
        if beside {
            return None;
        }
        let root = self.project.sources.root();
        self.project.store.read(self.project.files, root, id, &rel)
    }

    fn part_body_boxes(&self, part: &Part, cache: &mut BoxCache) -> Vec<Aabb> {
        if let Some(cached) = cache.by_file.get(&part.file) {
            return cached.clone();
        }
        let boxes = match self.glb_bytes(part) {
            Some(bytes) => {
                let anchors = self.anchors_of(part);
                glb_body_boxes(&bytes, &anchors)
            }
            None => Vec::new(),
        };
        cache.by_file.insert(part.file, boxes.clone());
        boxes
    }

    fn part_node_boxes(&self, part: &Part, cache: &mut BoxCache) -> Vec<NodeBox> {
        if let Some(cached) = cache.nodes.get(&part.file) {
            return cached.clone();
        }
        let boxes = match self.glb_bytes(part) {
            Some(bytes) => glb_node_boxes(&bytes, &self.anchors_of(part)),
            None => Vec::new(),
        };
        cache.nodes.insert(part.file, boxes.clone());
        boxes
    }

    /// Every body primitive under `inst`, as [`Circuit::instance_boxes`] walks them, with the
    /// instance it belongs to and that instance's frame in mm, placed in `world`.
    pub(super) fn instance_node_boxes(
        &self,
        inst: usize,
        world: Frame,
        trees: &mut BTreeMap<FileId, Value>,
        cache: &mut BoxCache,
    ) -> Vec<(usize, Frame, NodeBox)> {
        let mut out = Vec::new();
        let mut stack = vec![(inst, world)];
        while let Some((at, frame)) = stack.pop() {
            let Some(part) = self.part(at) else {
                continue;
            };
            for node in self.part_node_boxes(part, cache) {
                out.push((at, frame, node));
            }
            if !self.insts[at].children.is_empty() {
                let tree = self.tree(trees, part.file);
                for (name, &child) in &self.insts[at].children {
                    let place = placement(&tree["layout"][name.as_str()]).unwrap_or(Placement {
                        at: [0.0; 3],
                        rotate: [0.0; 3],
                    });
                    stack.push((child, frame.then(&Frame::placed(place))));
                }
            }
        }
        out
    }

    /// Every body box under `inst` (its own GLB and all children recursively, placed by each
    /// parent's `layout`), transformed by `world`.
    pub(super) fn instance_boxes(
        &self,
        inst: usize,
        world: &Mat4,
        trees: &mut BTreeMap<FileId, Value>,
        cache: &mut BoxCache,
    ) -> Vec<Aabb> {
        let mut out = Vec::new();
        let mut stack = vec![(inst, *world)];
        while let Some((at, matrix)) = stack.pop() {
            let Some(part) = self.part(at) else {
                continue;
            };
            for local in self.part_body_boxes(part, cache) {
                out.push(local.transform(&matrix));
            }
            if !self.insts[at].children.is_empty() {
                let tree = self.tree(trees, part.file);
                for (name, &child) in &self.insts[at].children {
                    let place = placement(&tree["layout"][name.as_str()]).unwrap_or(Placement {
                        at: [0.0; 3],
                        rotate: [0.0; 3],
                    });
                    stack.push((child, matrix.mul(&Mat4::from_placement(place))));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    /// A GLB that holds only `gltf`, its JSON chunk.
    fn glb(gltf: &Value) -> Vec<u8> {
        let mut chunk = serde_json::to_vec(gltf).unwrap();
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

    /// How many body boxes `gltf` gives, read on a thread of its own, so a walk that never
    /// ends fails the test instead of holding it.
    fn box_count(gltf: &Value) -> usize {
        let bytes = glb(gltf);
        let (sent, got) = mpsc::channel();
        std::thread::spawn(move || sent.send(glb_body_boxes(&bytes, &[]).len()));
        got.recv_timeout(Duration::from_secs(10))
            .expect("reading the GLB's body boxes ends")
    }

    fn with_nodes(nodes: Value) -> Value {
        json!({
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": nodes,
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
            "accessors": [{ "min": [0, 0, 0], "max": [0.001, 0.001, 0.001] }],
        })
    }

    #[test]
    fn a_joint_node_keeps_its_place_through_the_export_and_the_merge() {
        // Built by its model.py and the asset step, which puts the horn's node on its top.
        let glb = include_bytes!("../../tests/fixtures/mechanics/parts/test-servo/test-servo.glb");
        let horn = glb_nodes(glb)["horn"];
        for (k, want) in [0.0, 0.0, 31.0].into_iter().enumerate() {
            assert!(
                (horn.at[k] - want).abs() < 0.001,
                "the horn's node is at {:?}, not 31 mm up the shaft",
                horn.at
            );
        }
        assert_eq!(
            horn.turn,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        );
    }

    #[test]
    fn a_node_frame_composes_its_parents() {
        // The root's turn to +Y up is left out. Node 1 is 10 mm along X and a quarter turn
        // about Z, and its child node 2 is 5 mm along its X, so 5 mm along the part's Y.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let gltf = with_nodes(json!([
            { "rotation": [-s, 0, 0, s], "children": [1] },
            { "name": "arm", "translation": [0.01, 0, 0], "rotation": [0, 0, s, s], "children": [2] },
            { "name": "tip", "translation": [0.005, 0, 0] },
        ]));
        let nodes = glb_nodes(&glb(&gltf));
        let tip = nodes["tip"].at;
        assert!((tip[0] - 10.0).abs() < 1e-9 && (tip[1] - 5.0).abs() < 1e-9 && tip[2].abs() < 1e-9);
        assert!((nodes["tip"].turn[1][0] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn a_node_that_is_its_own_ancestor_is_read_once() {
        // Node 1 has the mesh. Nodes 2 and 3 are each other's child, and node 4 its own.
        let gltf = with_nodes(json!([
            { "children": [1, 2, 4] },
            { "mesh": 0, "children": [0] },
            { "children": [3] },
            { "children": [2] },
            { "children": [4] },
        ]));
        assert_eq!(box_count(&gltf), 1);
    }

    #[test]
    fn nodes_shared_by_many_parents_stop_at_the_node_count() {
        // Node 1 has the mesh, and each node after it lists the next twice, so a full walk
        // would visit 2^40 nodes.
        let mut nodes = vec![
            json!({ "children": [1] }),
            json!({ "mesh": 0, "children": [2, 2] }),
        ];
        nodes.extend((3..=41).map(|next| json!({ "children": [next, next] })));
        nodes.push(json!({}));
        assert_eq!(box_count(&with_nodes(Value::Array(nodes))), 1);
    }
}
