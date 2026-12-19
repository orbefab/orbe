//! What the scene build reads of a part's GLB, which is its nodes as three.js's GLTFLoader names
//! and nests them, each node's transform, and the box around each mesh. A model is drawn in the
//! part frame in mm, so its one root node must carry only glTF's -90 degree turn about X, which
//! the viewer drops, and its body is the root's children scaled from m to mm.

use serde_json::Value;

use super::math::{Aabb, M4, V3};

/// How far the root's turn may sit from glTF's -90 degrees about X.
const TURN_TOLERANCE: f64 = 1e-6;

/// One node of a model, as the viewer draws it.
#[derive(Debug)]
pub(crate) struct Node {
    /// Its name as three.js gives it, the GLB's with the characters a property path cannot
    /// hold dropped and a `_1`, `_2` added to a name already taken.
    pub(crate) name: String,
    /// Its transform in its parent node's frame.
    pub(crate) local: M4,
    pub(crate) children: Vec<usize>,
    /// The box around each mesh the node draws, in its own frame.
    pub(crate) meshes: Vec<Aabb>,
}

/// A part's model.
#[derive(Debug)]
pub(crate) struct Model {
    pub(crate) nodes: Vec<Node>,
    /// The root's children, which the body draws.
    pub(crate) body: Vec<usize>,
}

/// The scale from a GLB's m to the part frame's mm.
pub(crate) const BODY_SCALE: f64 = 1000.0;

/// A node found under a body.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Found {
    /// The node's transform in the frame of the group that holds the body.
    pub(crate) frame: M4,
    /// The transform of its parent, a node or the body, in that same frame.
    pub(crate) parent: M4,
}

impl Model {
    /// The first node under the body called `name`, in the order three.js's `getObjectByName`
    /// finds it.
    pub(crate) fn node(&self, name: &str) -> Option<Found> {
        fn find(model: &Model, at: usize, above: M4, name: &str) -> Option<Found> {
            let node = &model.nodes[at];
            let frame = above.mul(&node.local);
            if node.name == name {
                return Some(Found {
                    frame,
                    parent: above,
                });
            }
            node.children
                .iter()
                .find_map(|&child| find(model, child, frame, name))
        }
        let body = M4::scaling(BODY_SCALE);
        self.body.iter().find_map(|&at| find(self, at, body, name))
    }

    /// Adds the box of each mesh under the body to `out`, in the frame where the group that
    /// holds the body has transform `group`.
    pub(crate) fn boxes(&self, group: &M4, out: &mut Vec<Aabb>) {
        fn walk(model: &Model, at: usize, above: M4, out: &mut Vec<Aabb>) {
            let node = &model.nodes[at];
            let here = above.mul(&node.local);
            out.extend(node.meshes.iter().map(|mesh| mesh.transformed(&here)));
            for &child in &node.children {
                walk(model, child, here, out);
            }
        }
        let body = group.mul(&M4::scaling(BODY_SCALE));
        for &at in &self.body {
            walk(self, at, body, out);
        }
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

/// The name three.js's `PropertyBinding.sanitizeNodeName` makes of `name`. Each white space
/// becomes `_`, and `[`, `]`, `.`, `:` and `/` go.
fn sanitized(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '[' | ']' | '.' | ':' | '/'))
        .map(|c| if c.is_whitespace() { '_' } else { c })
        .collect()
}

/// The names GLTFLoader's `createUniqueName` has given out.
#[derive(Default)]
struct Names(std::collections::BTreeMap<String, u32>);

impl Names {
    fn unique(&mut self, name: &str) -> String {
        let name = sanitized(name);
        match self.0.get_mut(&name) {
            Some(count) => {
                *count += 1;
                format!("{name}_{count}")
            }
            None => {
                self.0.insert(name.clone(), 0);
                name
            }
        }
    }
}

fn numbers<const N: usize>(value: &Value, default: [f64; N]) -> [f64; N] {
    let mut out = default;
    if let Some(list) = value.as_array() {
        for (slot, item) in out.iter_mut().zip(list) {
            if let Some(number) = item.as_f64() {
                *slot = number;
            }
        }
    }
    out
}

/// A node's transform in its parent's frame.
fn local(node: &Value) -> M4 {
    if let Some(list) = node["matrix"].as_array() {
        let mut m = M4::IDENTITY;
        for (slot, item) in m.0.iter_mut().zip(list) {
            *slot = item.as_f64().unwrap_or(0.0);
        }
        return m;
    }
    M4::compose(
        numbers(&node["translation"], [0.0; 3]),
        numbers(&node["rotation"], [0.0, 0.0, 0.0, 1.0]),
        numbers(&node["scale"], [1.0; 3]),
    )
}

/// The box around a primitive's positions, from its accessor's `min` and `max`, as GLTFLoader
/// sets it, else from the positions themselves.
fn mesh_box(json: &Value, bin: &[u8], primitive: &Value) -> Result<Aabb, String> {
    let index = primitive["attributes"]["POSITION"]
        .as_u64()
        .ok_or("a mesh has no POSITION")?;
    let accessor = &json["accessors"][index as usize];
    let normalized = accessor["normalized"].as_bool() == Some(true);
    let kind = accessor["componentType"].as_u64().unwrap_or(5126);
    // A normalized integer reads as a share of its type's largest value.
    let unit = match (normalized, kind) {
        (false, _) | (_, 5126) => 1.0,
        (true, 5120) => 127.0,
        (true, 5121) => 255.0,
        (true, 5122) => 32767.0,
        (true, 5123) => 65535.0,
        (true, _) => 1.0,
    };
    if let (Some(min), Some(max)) = (accessor["min"].as_array(), accessor["max"].as_array())
        && min.len() == 3
        && max.len() == 3
    {
        let min: V3 = numbers(&accessor["min"], [0.0; 3]);
        let max: V3 = numbers(&accessor["max"], [0.0; 3]);
        let unit = |v: f64| if unit == 1.0 { v } else { v * (1.0 / unit) };
        return Ok(Aabb {
            min: min.map(unit),
            max: max.map(unit),
        });
    }
    // Only the float positions the catalog writes are read here.
    if kind != 5126 || accessor["type"].as_str() != Some("VEC3") {
        return Err("a mesh's positions are not plain floats and carry no bounds".into());
    }
    let view = &json["bufferViews"][accessor["bufferView"]
        .as_u64()
        .ok_or("a mesh's positions have no buffer view")?
        as usize];
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize
        + accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
    let stride = view["byteStride"].as_u64().map_or(12, |s| s as usize);
    let count = accessor["count"].as_u64().unwrap_or(0) as usize;
    let mut out = Aabb::EMPTY;
    for k in 0..count {
        let mut point = [0.0; 3];
        for (axis, slot) in point.iter_mut().enumerate() {
            let at = start + k * stride + axis * 4;
            let word = u32_at(bin, at).ok_or("a mesh's positions run past the GLB's data")?;
            *slot = f64::from(f32::from_bits(word));
        }
        out.add(point);
    }
    Ok(out)
}

/// Reads `bytes` as a GLB the viewer draws, or says why it cannot, each reason after `url`.
pub(crate) fn read(url: &str, bytes: &[u8]) -> Result<Model, String> {
    read_glb(bytes).map_err(|why| format!("{url}: {why}"))
}

fn read_glb(bytes: &[u8]) -> Result<Model, String> {
    if bytes.get(0..4) != Some(b"glTF") {
        return Err("not a GLB".into());
    }
    let json_length = u32_at(bytes, 12).ok_or("the GLB ends in its header")? as usize;
    let json_bytes = bytes
        .get(20..20 + json_length)
        .ok_or("the GLB ends in its JSON")?;
    let json: Value = serde_json::from_slice(json_bytes).map_err(|e| e.to_string())?;
    let bin_at = 20 + json_length;
    let bin = match u32_at(bytes, bin_at) {
        Some(length) => bytes
            .get(bin_at + 8..bin_at + 8 + length as usize)
            .ok_or("the GLB ends in its data")?,
        None => &[],
    };
    let written: &[Value] = json["nodes"].as_array().map_or(&[], Vec::as_slice);
    let scene = json["scene"].as_u64().unwrap_or(0) as usize;
    let roots: Vec<usize> = json["scenes"][scene]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .map(|r| r as usize)
        .collect();
    let [root] = roots[..] else {
        return Err(format!(
            "the GLB has {} root nodes, and the viewer takes one",
            roots.len()
        ));
    };
    let root_node = written.get(root).ok_or("the GLB's root node is missing")?;
    let turn = std::f64::consts::FRAC_1_SQRT_2;
    let only_turn = if root_node.get("matrix").is_some() {
        let want = M4::compose([0.0; 3], [-turn, 0.0, 0.0, turn], [1.0; 3]);
        local(root_node)
            .0
            .iter()
            .zip(want.0)
            .all(|(a, b)| (a - b).abs() < TURN_TOLERANCE)
    } else {
        let q = numbers(&root_node["rotation"], [0.0, 0.0, 0.0, 1.0]);
        let t = numbers(&root_node["translation"], [0.0; 3]);
        let s = numbers(&root_node["scale"], [1.0; 3]);
        q.iter()
            .zip([-turn, 0.0, 0.0, turn])
            .all(|(a, b)| (a - b).abs() < TURN_TOLERANCE)
            && t.iter().map(|v| v * v).sum::<f64>() == 0.0
            && s == [1.0; 3]
    };
    if !only_turn {
        return Err("the GLB's root must carry exactly glTF's -90 degree turn about X".into());
    }
    if root_node.get("mesh").is_some() {
        return Err(
            "the GLB's root node has a mesh, and the viewer draws only the root's children".into(),
        );
    }

    // GLTFLoader names each node as it reaches it, the root first and then each node before its
    // children. Each mesh it then names as it loads it, after every node.
    let mut names = Names::default();
    let mut order = Vec::new();
    let mut stack = vec![root];
    let mut seen = vec![false; written.len()];
    while let Some(at) = stack.pop() {
        if at >= written.len() {
            return Err(format!("a node names node {at}, which the GLB lacks"));
        }
        if std::mem::replace(&mut seen[at], true) {
            return Err(format!("node {at} sits under two nodes"));
        }
        order.push(at);
        let children: Vec<usize> = written[at]["children"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .map(|c| c as usize)
            .collect();
        stack.extend(children.iter().rev());
    }
    let mut node_names = vec![String::new(); written.len()];
    for &at in &order {
        if let Some(name) = written[at]["name"].as_str().filter(|n| !n.is_empty()) {
            node_names[at] = names.unique(name);
        }
    }
    // Each mesh's uses, so a mesh two nodes draw gets the suffix three gives each copy.
    let mut uses = std::collections::BTreeMap::<u64, (u32, u32)>::new();
    for &at in &order {
        if let Some(mesh) = written[at]["mesh"].as_u64() {
            uses.entry(mesh).or_default().0 += 1;
        }
    }
    let mut nodes: Vec<Node> = Vec::with_capacity(written.len());
    let mut mesh_names = std::collections::BTreeMap::<u64, Vec<String>>::new();
    // Per node, the meshes three draws as its children when its mesh has several primitives.
    let mut extra: Vec<Vec<(String, Aabb)>> = vec![Vec::new(); written.len()];
    for (at, node) in written.iter().enumerate() {
        nodes.push(Node {
            name: node_names[at].clone(),
            local: local(node),
            children: node["children"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .map(|c| c as usize)
                .collect(),
            meshes: Vec::new(),
        });
    }
    for &at in &order {
        let Some(mesh) = written[at]["mesh"].as_u64() else {
            continue;
        };
        let primitives: &[Value] = json["meshes"][mesh as usize]["primitives"]
            .as_array()
            .map_or(&[], Vec::as_slice);
        let given = mesh_names.entry(mesh).or_insert_with(|| {
            let base = json["meshes"][mesh as usize]["name"]
                .as_str()
                .map_or_else(|| format!("mesh_{mesh}"), String::from);
            primitives.iter().map(|_| names.unique(&base)).collect()
        });
        let boxes = primitives
            .iter()
            .map(|primitive| mesh_box(&json, bin, primitive))
            .collect::<Result<Vec<_>, _>>()?;
        let (count, used) = uses.get_mut(&mesh).expect("each mesh is counted");
        let suffix = if *count > 1 {
            *used += 1;
            format!("_instance_{}", *used - 1)
        } else {
            String::new()
        };
        if boxes.len() == 1 {
            // The node is the mesh, and keeps the mesh's name when it has none of its own.
            if nodes[at].name.is_empty() {
                nodes[at].name = format!("{}{suffix}", given[0]);
            }
            nodes[at].meshes = boxes;
        } else {
            // The node is a group of one mesh per primitive.
            for (k, mesh_box) in boxes.into_iter().enumerate() {
                extra[at].push((format!("{}{suffix}", given[k]), mesh_box));
            }
        }
    }
    for (at, meshes) in extra.into_iter().enumerate() {
        // Three adds a group's meshes before the node's children.
        let mut children = Vec::new();
        for (name, mesh_box) in meshes {
            children.push(nodes.len());
            nodes.push(Node {
                name,
                local: M4::IDENTITY,
                children: Vec::new(),
                meshes: vec![mesh_box],
            });
        }
        children.append(&mut nodes[at].children);
        nodes[at].children = children;
    }
    let body = nodes[root].children.clone();
    Ok(Model { nodes, body })
}
