//! A part's model with its geometry: the nodes as the scene build reads and names them, and each
//! mesh's positions, normals, indices and finish. The catalog's models carry no textures.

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
    /// Each mesh's primitives, by the GLB's mesh index.
    pub(crate) meshes: Vec<Vec<Prim>>,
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

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn index(value: &Value) -> Option<usize> {
    value.as_u64().and_then(|n| usize::try_from(n).ok())
}

/// The bytes of a GLB as the renderer draws them, or why they cannot be drawn.
pub(crate) fn read(bytes: &[u8]) -> Result<Model, String> {
    let tree = orbe_session::model_tree(bytes)?;
    let json_len = u32_at(bytes, 12).ok_or("the GLB ends in its header")? as usize;
    let json_end = json_len.checked_add(20).ok_or("the GLB ends in its JSON")?;
    let json: Value =
        serde_json::from_slice(bytes.get(20..json_end).ok_or("the GLB ends in its JSON")?)
            .map_err(|e| e.to_string())?;
    let bin = match u32_at(bytes, json_end) {
        Some(length) => {
            let start = json_end + 8;
            bytes
                .get(start..start.saturating_add(length as usize))
                .ok_or("the GLB ends in its data")?
        }
        None => &[],
    };
    let accessor = |at: usize, want: usize| -> Result<Vec<f32>, String> {
        let a = &json["accessors"][at];
        let count = index(&a["count"]).ok_or("an accessor has no count")?;
        let comps = match a["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            _ => return Err("an accessor's type is not read".into()),
        };
        if comps != want {
            return Err(format!(
                "an accessor has {comps} components, and {want} are read"
            ));
        }
        let view = &json["bufferViews"]
            [index(&a["bufferView"]).ok_or("an accessor has no buffer view")?];
        let start = index(&view["byteOffset"]).unwrap_or(0) + index(&a["byteOffset"]).unwrap_or(0);
        let kind = a["componentType"].as_u64().unwrap_or(0);
        let size = match kind {
            5126 | 5125 => 4,
            5123 | 5122 => 2,
            5121 | 5120 => 1,
            _ => return Err(format!("component type {kind} is not read")),
        };
        let stride = index(&view["byteStride"]).unwrap_or(size * comps);
        let mut out = Vec::with_capacity(count.saturating_mul(comps).min(1 << 24));
        for k in 0..count {
            for c in 0..comps {
                let at = start + k * stride + c * size;
                let s = bin
                    .get(at..at + size)
                    .ok_or("an accessor runs past the GLB's data")?;
                out.push(match kind {
                    5126 => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                    5125 => u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32,
                    5123 => f32::from(u16::from_le_bytes([s[0], s[1]])),
                    5122 => f32::from(i16::from_le_bytes([s[0], s[1]])),
                    5121 => f32::from(s[0]),
                    _ => f32::from(s[0] as i8),
                });
            }
        }
        Ok(out)
    };
    let indices = |at: usize| -> Result<Vec<u32>, String> {
        let a = &json["accessors"][at];
        let count = index(&a["count"]).ok_or("an accessor has no count")?;
        let view = &json["bufferViews"]
            [index(&a["bufferView"]).ok_or("an accessor has no buffer view")?];
        let start = index(&view["byteOffset"]).unwrap_or(0) + index(&a["byteOffset"]).unwrap_or(0);
        let size = match a["componentType"].as_u64() {
            Some(5125) => 4,
            Some(5123) => 2,
            Some(5121) => 1,
            _ => return Err("an index accessor's type is not read".into()),
        };
        let mut out = Vec::with_capacity(count.min(1 << 24));
        for k in 0..count {
            let at = start + k * size;
            let s = bin
                .get(at..at + size)
                .ok_or("indices run past the GLB's data")?;
            out.push(match size {
                4 => u32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                2 => u32::from(u16::from_le_bytes([s[0], s[1]])),
                _ => u32::from(s[0]),
            });
        }
        Ok(out)
    };
    let mut meshes = Vec::new();
    for mesh in json["meshes"].as_array().into_iter().flatten() {
        let mut prims = Vec::new();
        for p in mesh["primitives"].as_array().into_iter().flatten() {
            if p["mode"].as_u64().unwrap_or(4) != 4 {
                return Err("a primitive is not triangles".into());
            }
            let pos: Vec<[f32; 3]> = accessor(
                index(&p["attributes"]["POSITION"]).ok_or("a mesh has no POSITION")?,
                3,
            )?
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| [c[0], c[1], c[2]])
            .collect();
            let nrm: Vec<[f32; 3]> = match index(&p["attributes"]["NORMAL"]) {
                Some(at) => accessor(at, 3)?
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|c| [c[0], c[1], c[2]])
                    .collect(),
                None => Vec::new(),
            };
            let idx = match index(&p["indices"]) {
                Some(at) => indices(at)?,
                None => (0..pos.len() as u32).collect(),
            };
            if idx.iter().any(|&i| i as usize >= pos.len()) || idx.len() % 3 != 0 {
                return Err("a mesh's indices name no position".into());
            }
            prims.push(Prim {
                pos,
                nrm,
                idx,
                material: index(&p["material"]),
            });
        }
        meshes.push(prims);
    }
    let finishes = json["materials"]
        .as_array()
        .into_iter()
        .flatten()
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
    for node in &tree.nodes {
        for &(mesh, prim) in &node.primitives {
            if meshes
                .get(mesh)
                .and_then(|m: &Vec<Prim>| m.get(prim))
                .is_none()
            {
                return Err("a node draws a mesh the GLB lacks".into());
            }
        }
    }
    Ok(Model {
        tree,
        meshes,
        finishes,
    })
}
