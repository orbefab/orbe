//! A part's model with its geometry: the nodes as the scene build reads and names them, and each
//! mesh's positions, normals, indices and finish. The catalog's models carry no textures.

use std::collections::BTreeMap;

use orbe_session::ModelTree;
use serde_json::Value;

use crate::math::M4;

/// One primitive of a mesh.
pub(crate) struct Prim {
    pub(crate) pos: Vec<[f32; 3]>,
    /// One per position, or empty when the GLB gives none.
    pub(crate) nrm: Vec<[f32; 3]>,
    pub(crate) idx: Vec<u32>,
    pub(crate) material: Option<usize>,
}

/// A finish as glTF's metallic-roughness model gives it.
#[derive(Clone, Copy)]
pub(crate) struct Finish {
    /// Linear RGB and alpha.
    pub(crate) base: [f32; 4],
    pub(crate) metallic: f32,
    pub(crate) roughness: f32,
    pub(crate) double_sided: bool,
    /// Blended by its alpha, as `alphaMode` `BLEND`.
    pub(crate) blend: bool,
}

/// glTF's finish for a primitive with no material.
pub(crate) const DEFAULT_FINISH: Finish = Finish {
    base: [1.0; 4],
    metallic: 1.0,
    roughness: 1.0,
    double_sided: false,
    blend: false,
};

pub(crate) struct Model {
    pub(crate) tree: ModelTree,
    /// Each mesh a node draws, by the GLB's mesh index and the primitive's index in it.
    pub(crate) meshes: BTreeMap<(usize, usize), Prim>,
    pub(crate) finishes: Vec<Finish>,
}

/// The scale from a GLB's m to the part frame's mm.
const BODY_SCALE: f64 = 1000.0;

impl Model {
    /// The first node under the body called `name`, in the order three.js's `getObjectByName`
    /// finds it.
    pub(crate) fn node(&self, name: &str) -> Option<usize> {
        fn find(tree: &ModelTree, at: usize, name: &str) -> Option<usize> {
            if tree.nodes[at].name == name {
                return Some(at);
            }
            tree.nodes[at]
                .children
                .iter()
                .find_map(|&child| find(tree, child, name))
        }
        self.tree
            .body
            .iter()
            .find_map(|&at| find(&self.tree, at, name))
    }

    /// Each node under the body with its parent, parents first, and the body's own scale as
    /// the transform above the body's nodes.
    pub(crate) fn walk(&self) -> Vec<(usize, Option<usize>)> {
        let mut out = Vec::new();
        let mut stack: Vec<(usize, Option<usize>)> =
            self.tree.body.iter().rev().map(|&at| (at, None)).collect();
        while let Some((at, parent)) = stack.pop() {
            out.push((at, parent));
            for &child in self.tree.nodes[at].children.iter().rev() {
                stack.push((child, Some(at)));
            }
        }
        out
    }

    pub(crate) fn body_scale() -> M4 {
        M4::scale(BODY_SCALE)
    }

    pub(crate) fn local(&self, at: usize) -> M4 {
        M4::columns(&self.tree.nodes[at].local)
    }
}

/// The bytes of a GLB as the renderer draws them, or why they cannot be drawn. The session's
/// reader reads the geometry, with its limits, so the build and the picture read one model.
pub(crate) fn read(bytes: &[u8]) -> Result<Model, String> {
    let read = orbe_session::model_geometry(bytes)?;
    let finishes = read
        .materials
        .iter()
        .map(|m| {
            let pbr = &m["pbrMetallicRoughness"];
            let factor = |i: usize| {
                pbr["baseColorFactor"]
                    .get(i)
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32
            };
            Finish {
                base: [factor(0), factor(1), factor(2), factor(3)],
                metallic: pbr["metallicFactor"].as_f64().unwrap_or(1.0) as f32,
                roughness: pbr["roughnessFactor"].as_f64().unwrap_or(1.0) as f32,
                double_sided: m["doubleSided"].as_bool().unwrap_or(false),
                blend: m["alphaMode"].as_str() == Some("BLEND"),
            }
        })
        .collect();
    let meshes = read
        .primitives
        .into_iter()
        .map(|(at, p)| {
            (
                at,
                Prim {
                    pos: p.positions,
                    nrm: p.normals,
                    idx: p.indices,
                    material: p.material,
                },
            )
        })
        .collect();
    Ok(Model {
        tree: read.tree,
        meshes,
        finishes,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const TURN: f64 = std::f64::consts::FRAC_1_SQRT_2;

    /// The bytes of a GLB of `json` and the data `data`.
    fn file(json: &Value, data: &[u8]) -> Vec<u8> {
        let mut text = json.to_string().into_bytes();
        while !text.len().is_multiple_of(4) {
            text.push(b' ');
        }
        let length = 12 + 8 + text.len() + 8 + data.len();
        let mut file = Vec::with_capacity(length);
        file.extend(b"glTF");
        file.extend(2u32.to_le_bytes());
        file.extend((length as u32).to_le_bytes());
        file.extend((text.len() as u32).to_le_bytes());
        file.extend(0x4e4f_534au32.to_le_bytes());
        file.extend(&text);
        file.extend((data.len() as u32).to_le_bytes());
        file.extend(0x004e_4942u32.to_le_bytes());
        file.extend(data);
        file
    }

    /// `count` positions of three floats, 12 bytes each.
    fn positions(count: usize) -> Vec<u8> {
        (0..count * 3)
            .flat_map(|k| (k as f32 * 1e-4).to_le_bytes())
            .collect()
    }

    /// A GLB whose one node draws mesh 0, three positions with normals, beside a mesh 1 no
    /// node draws, which claims a billion positions on a stride of 0. `normal` is laid over
    /// mesh 0's NORMAL accessor and `view` over that accessor's buffer view.
    fn glb(normal: Value, view: Value) -> Vec<u8> {
        let mut json = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [
                { "rotation": [-TURN, 0.0, 0.0, TURN], "children": [1] },
                { "name": "body", "mesh": 0 },
            ],
            "meshes": [
                { "primitives": [{ "attributes": { "POSITION": 0, "NORMAL": 1 } }] },
                { "primitives": [{ "attributes": { "POSITION": 2, "NORMAL": 2 } }] },
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
                  "min": [0, 0, 0], "max": [1, 1, 1] },
                { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 2, "componentType": 5126, "count": 1_000_000_000u64,
                  "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 1] },
            ],
            "bufferViews": [
                { "buffer": 0, "byteLength": 36 },
                { "buffer": 0, "byteLength": 36 },
                { "buffer": 0, "byteLength": 12, "byteStride": 0 },
            ],
            "buffers": [{ "byteLength": 36 }],
        });
        for (list, with) in [("accessors", normal), ("bufferViews", view)] {
            if let (Some(slot), Some(with)) = (json[list][1].as_object_mut(), with.as_object()) {
                slot.extend(with.clone());
            }
        }
        file(&json, &positions(3))
    }

    #[test]
    fn a_model_reads_only_the_meshes_its_nodes_draw() {
        let model = read(&glb(json!({}), json!({}))).expect("reads");
        assert_eq!(model.meshes.keys().copied().collect::<Vec<_>>(), [(0, 0)]);
        assert_eq!(model.meshes[&(0, 0)].pos.len(), 3);
        assert_eq!(model.meshes[&(0, 0)].nrm.len(), 3);
        assert_eq!(model.meshes[&(0, 0)].idx, [0, 1, 2]);
    }

    #[test]
    fn elements_closer_than_their_size_are_refused_before_a_value_is_read() {
        for stride in [0, 4, 11] {
            let refused = read(&glb(
                json!({ "count": 1_000_000_000u64 }),
                json!({ "byteStride": stride }),
            ));
            assert_eq!(
                refused.err(),
                Some(format!(
                    "model: an accessor's elements are {stride} bytes apart, and each takes 12"
                ))
            );
        }
    }

    #[test]
    fn a_count_offset_or_stride_past_the_data_is_refused_without_a_panic() {
        let past = Some("model: an accessor runs past the GLB's data");
        for (normal, view) in [
            (json!({ "count": 4 }), json!({})),
            (json!({ "count": 1_000_000_000u64 }), json!({})),
            (json!({ "count": u64::MAX }), json!({})),
            (
                json!({ "byteOffset": 1u64 << 63 }),
                json!({ "byteOffset": 1u64 << 63 }),
            ),
            (json!({ "byteOffset": u64::MAX }), json!({})),
            (json!({}), json!({ "byteStride": u64::MAX })),
            (json!({}), json!({ "byteStride": 1u64 << 62 })),
        ] {
            assert_eq!(read(&glb(normal, view)).err().as_deref(), past);
        }
    }

    #[test]
    fn a_model_whose_drawn_meshes_hold_too_many_values_is_refused() {
        // Forty thousand primitives over one accessor of 100 positions, each read and counted.
        let primitive = json!({ "attributes": { "POSITION": 0 } });
        let json = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [
                { "rotation": [-TURN, 0.0, 0.0, TURN], "children": [1] },
                { "name": "body", "mesh": 0 },
            ],
            "meshes": [{ "primitives": vec![primitive; 40_000] }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 99, "type": "VEC3",
                  "min": [0, 0, 0], "max": [1, 1, 1] },
            ],
            "bufferViews": [{ "buffer": 0, "byteLength": 1188 }],
            "buffers": [{ "byteLength": 1188 }],
        });
        assert_eq!(
            read(&file(&json, &positions(99))).err().as_deref(),
            Some("model: the GLB's drawn meshes hold over 10000000 values")
        );
    }

    #[test]
    fn a_mesh_is_counted_for_each_node_that_draws_it() {
        // One mesh of 10,000 triangles, read once, drawn by 400 nodes. Each drawing copies it.
        let indices: Vec<u8> = (0..30_000).map(|k| (k % 100) as u8).collect();
        let mut data = positions(100);
        data.extend(&indices);
        let mut nodes = vec![json!({ "rotation": [-TURN, 0.0, 0.0, TURN], "children": [] })];
        for k in 1..=400 {
            nodes[0]["children"]
                .as_array_mut()
                .expect("a list")
                .push(json!(k));
            nodes.push(json!({ "mesh": 0 }));
        }
        let json = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": nodes,
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1 }] }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 100, "type": "VEC3",
                  "min": [0, 0, 0], "max": [1, 1, 1] },
                { "bufferView": 1, "componentType": 5121, "count": 30_000, "type": "SCALAR" },
            ],
            "bufferViews": [
                { "buffer": 0, "byteLength": 1200 },
                { "buffer": 0, "byteOffset": 1200, "byteLength": 30_000 },
            ],
            "buffers": [{ "byteLength": 31_200 }],
        });
        assert_eq!(
            read(&file(&json, &data)).err().as_deref(),
            Some("model: the GLB's drawn meshes hold over 10000000 values")
        );
    }
}
