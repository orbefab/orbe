//! A GLB reader for the catalog's models: positions, normals, indices and metallic-roughness
//! factors. No textures, which the catalog's GLBs do not use.

use super::math::{M4, V3, v3};
use serde_json::Value;

pub struct Prim {
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    pub idx: Vec<u32>,
    pub material: Option<usize>,
}

#[derive(Clone)]
pub struct GlbMaterial {
    pub base: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub double_sided: bool,
    pub blend: bool,
}

pub struct Node {
    pub name: String,
    pub mesh: Option<usize>,
    pub children: Vec<usize>,
    pub local: M4,
}

pub struct Glb {
    pub nodes: Vec<Node>,
    pub meshes: Vec<Vec<Prim>>,
    pub materials: Vec<GlbMaterial>,
    /// The children of the one root node, which carries glTF's turn and is dropped.
    pub body: Vec<usize>,
}

fn u32le(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| "short GLB".to_string())
}

pub fn parse(bytes: &[u8]) -> Result<Glb, String> {
    if bytes.get(0..4) != Some(b"glTF") {
        return Err("not a GLB".into());
    }
    let json_len = u32le(bytes, 12)? as usize;
    let json: Value = serde_json::from_slice(&bytes[20..20 + json_len]).map_err(|e| e.to_string())?;
    let bin_at = 20 + json_len;
    let bin_len = u32le(bytes, bin_at).unwrap_or(0) as usize;
    let bin = bytes.get(bin_at + 8..bin_at + 8 + bin_len).unwrap_or(&[]);

    let accessor = |i: usize| -> Result<(Vec<f32>, usize), String> {
        let a = &json["accessors"][i];
        let count = a["count"].as_u64().ok_or("accessor count")? as usize;
        let comps = match a["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            _ => return Err("accessor type".into()),
        };
        let view = &json["bufferViews"][a["bufferView"].as_u64().ok_or("bufferView")? as usize];
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let ctype = a["componentType"].as_u64().unwrap_or(0);
        let size = match ctype {
            5126 | 5125 => 4,
            5123 | 5122 => 2,
            5121 | 5120 => 1,
            _ => return Err(format!("component type {ctype}")),
        };
        let stride = view["byteStride"].as_u64().map(|s| s as usize).unwrap_or(size * comps);
        let mut out = Vec::with_capacity(count * comps);
        for k in 0..count {
            for c in 0..comps {
                let at = start + k * stride + c * size;
                let s = bin.get(at..at + size).ok_or("accessor out of range")?;
                out.push(match ctype {
                    5126 => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                    5125 => u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32,
                    5123 => u16::from_le_bytes([s[0], s[1]]) as f32,
                    5122 => i16::from_le_bytes([s[0], s[1]]) as f32,
                    5121 => s[0] as f32,
                    _ => s[0] as i8 as f32,
                });
            }
        }
        Ok((out, comps))
    };
    let index_accessor = |i: usize| -> Result<Vec<u32>, String> {
        let a = &json["accessors"][i];
        let count = a["count"].as_u64().ok_or("count")? as usize;
        let view = &json["bufferViews"][a["bufferView"].as_u64().ok_or("bufferView")? as usize];
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let ctype = a["componentType"].as_u64().unwrap_or(0);
        let mut out = Vec::with_capacity(count);
        for k in 0..count {
            out.push(match ctype {
                5125 => u32le(bin, start + k * 4)?,
                5123 => {
                    let s = bin.get(start + k * 2..start + k * 2 + 2).ok_or("index range")?;
                    u16::from_le_bytes([s[0], s[1]]) as u32
                }
                _ => *bin.get(start + k).ok_or("index range")? as u32,
            });
        }
        Ok(out)
    };

    let mut meshes = Vec::new();
    for m in json["meshes"].as_array().into_iter().flatten() {
        let mut prims = Vec::new();
        for p in m["primitives"].as_array().into_iter().flatten() {
            let (pos, _) = accessor(p["attributes"]["POSITION"].as_u64().ok_or("POSITION")? as usize)?;
            let pos: Vec<[f32; 3]> = pos.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
            let nrm: Vec<[f32; 3]> = match p["attributes"]["NORMAL"].as_u64() {
                Some(i) => accessor(i as usize)?.0.chunks(3).map(|c| [c[0], c[1], c[2]]).collect(),
                None => Vec::new(),
            };
            let idx = match p["indices"].as_u64() {
                Some(i) => index_accessor(i as usize)?,
                None => (0..pos.len() as u32).collect(),
            };
            prims.push(Prim { pos, nrm, idx, material: p["material"].as_u64().map(|m| m as usize) });
        }
        meshes.push(prims);
    }
    let materials = json["materials"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            let pbr = &m["pbrMetallicRoughness"];
            let base = pbr["baseColorFactor"]
                .as_array()
                .map(|a| {
                    let f = |i: usize| a.get(i).and_then(Value::as_f64).unwrap_or(1.0) as f32;
                    [f(0), f(1), f(2), f(3)]
                })
                .unwrap_or([1.0; 4]);
            GlbMaterial {
                base,
                metallic: pbr["metallicFactor"].as_f64().unwrap_or(1.0) as f32,
                roughness: pbr["roughnessFactor"].as_f64().unwrap_or(1.0) as f32,
                double_sided: m["doubleSided"].as_bool().unwrap_or(false),
                blend: m["alphaMode"].as_str() == Some("BLEND"),
            }
        })
        .collect();
    let nodes: Vec<Node> = json["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| {
            let f = |key: &str, i: usize, d: f64| n[key].get(i).and_then(Value::as_f64).unwrap_or(d);
            let local = if let Some(m) = n["matrix"].as_array() {
                let g = |i: usize| m.get(i).and_then(Value::as_f64).unwrap_or(0.0);
                // glTF matrices are column-major.
                M4([
                    [g(0), g(4), g(8), g(12)],
                    [g(1), g(5), g(9), g(13)],
                    [g(2), g(6), g(10), g(14)],
                    [g(3), g(7), g(11), g(15)],
                ])
            } else {
                let t = v3(f("translation", 0, 0.0), f("translation", 1, 0.0), f("translation", 2, 0.0));
                let q = M4::quat(f("rotation", 0, 0.0), f("rotation", 1, 0.0), f("rotation", 2, 0.0), f("rotation", 3, 1.0));
                let s = v3(f("scale", 0, 1.0), f("scale", 1, 1.0), f("scale", 2, 1.0));
                M4::translate(t).mul(&q).mul(&M4::scale3(s))
            };
            Node {
                name: n["name"].as_str().unwrap_or("").to_string(),
                mesh: n["mesh"].as_u64().map(|m| m as usize),
                children: n["children"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|c| c as usize).collect(),
                local,
            }
        })
        .collect();
    let scene = json["scene"].as_u64().unwrap_or(0) as usize;
    let roots: Vec<usize> = json["scenes"][scene]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .map(|r| r as usize)
        .collect();
    if roots.len() != 1 {
        return Err(format!("the GLB has {} root nodes, and the viewer takes one", roots.len()));
    }
    let body = nodes.get(roots[0]).map(|r| r.children.clone()).unwrap_or_default();
    Ok(Glb { nodes, meshes, materials, body })
}

/// Each mesh primitive under the body, with its node path and its transform in the part frame
/// in mm.
pub struct Placed<'a> {
    pub prim: &'a Prim,
    /// Names of the node and every ancestor up to the body.
    pub names: Vec<&'a str>,
    pub matrix: M4,
}

pub fn walk(glb: &Glb) -> Vec<Placed<'_>> {
    let mut out = Vec::new();
    fn go<'a>(glb: &'a Glb, i: usize, parent: M4, names: &mut Vec<&'a str>, out: &mut Vec<Placed<'a>>) {
        let node = &glb.nodes[i];
        let m = parent.mul(&node.local);
        names.push(&node.name);
        if let Some(mesh) = node.mesh {
            for prim in &glb.meshes[mesh] {
                out.push(Placed { prim, names: names.clone(), matrix: m });
            }
        }
        for &c in &node.children {
            go(glb, c, m, names, out);
        }
        names.pop();
    }
    let mut names = Vec::new();
    for &c in &glb.body {
        go(glb, c, M4::scale(1000.0), &mut names, &mut out);
    }
    out
}

pub fn bounds(points: &[[f32; 3]]) -> (V3, V3) {
    let mut lo = v3(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = -lo;
    for p in points {
        let q = v3(p[0] as f64, p[1] as f64, p[2] as f64);
        lo = lo.min(q);
        hi = hi.max(q);
    }
    (lo, hi)
}

/// The transform of the first node named `name`, in the part frame in mm.
pub fn node_matrix(glb: &Glb, name: &str) -> Option<M4> {
    fn go(glb: &Glb, i: usize, parent: M4, name: &str) -> Option<M4> {
        let node = &glb.nodes[i];
        let m = parent.mul(&node.local);
        if node.name == name {
            return Some(m);
        }
        node.children.iter().find_map(|&c| go(glb, c, m, name))
    }
    glb.body.iter().find_map(|&c| go(glb, c, M4::scale(1000.0), name))
}
