//! What the scene build reads of a part's GLB, which is its nodes as three.js's GLTFLoader names
//! and nests them, each node's transform, and the box around each mesh. A model is drawn in the
//! part frame in mm, so its one root node must carry only glTF's -90 degree turn about X, which
//! the viewer drops, and its body is the root's children scaled from m to mm.

use serde_json::Value;

use super::math::{Aabb, M4, V3};

/// How far the root's turn may sit from glTF's -90 degrees about X.
const TURN_TOLERANCE: f64 = 1e-6;

/// The most levels of nodes a model may nest, so walking it cannot run out of stack. A catalog
/// model nests three.
const MOST_LEVELS: usize = 256;

/// The most nodes a model may draw, counting the one three.js adds for each primitive of a mesh
/// with several, so a small GLB whose nodes share a mesh cannot grow without bound. A catalog
/// model draws at most 58.
const MOST_NODES: usize = 100_000;

/// The most positions a model's meshes with no bounds may hold, counted each time one is read,
/// so a small GLB whose primitives share a long run of positions cannot keep the reader busy. A
/// catalog model gives every mesh its bounds and reads none.
const MOST_POSITIONS: usize = 10_000_000;

/// The bytes one position takes, three 32-bit floats.
const POSITION_BYTES: usize = 12;

/// Why a mesh's positions cannot be read.
const POSITIONS_PAST_DATA: &str = "a mesh's positions run past the GLB's data";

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
    /// Each mesh the node draws, as the GLB's mesh index and the primitive's index in it, one
    /// per box in `meshes`.
    pub(crate) primitives: Vec<(usize, usize)>,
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

/// A mesh index the GLB wrote, which [`read`] has found in its `meshes`.
/// A mesh three draws as a node's child: its name, its box, and its mesh and primitive.
type Extra = (String, Aabb, (usize, usize));

fn mesh_index(mesh: u64) -> usize {
    usize::try_from(mesh).unwrap_or(usize::MAX)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

/// `value` as an index into a list. One too large for this machine's `usize` becomes
/// `usize::MAX`, which no list reaches, so it reads as missing here as it would anywhere.
fn index(value: &Value) -> Option<usize> {
    value
        .as_u64()
        .map(|n| usize::try_from(n).unwrap_or(usize::MAX))
}

/// `value` as a byte offset, length or count, or `default` when the GLB leaves it out.
fn size(value: &Value, default: usize) -> Result<usize, &'static str> {
    match value.as_u64() {
        Some(n) => usize::try_from(n).map_err(|_| POSITIONS_PAST_DATA),
        None => Ok(default),
    }
}

/// Whether JavaScript's `\s` matches `c`. It differs from `char::is_whitespace` in two
/// characters, U+0085, which it leaves out, and U+FEFF, which it takes.
fn js_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

/// The name three.js's `PropertyBinding.sanitizeNodeName` makes of `name`. Each white space
/// becomes `_`, and `[`, `]`, `.`, `:` and `/` go.
fn sanitized(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '[' | ']' | '.' | ':' | '/'))
        .map(|c| if js_space(c) { '_' } else { c })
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
/// sets it, else from the positions themselves, which `read` counts.
fn mesh_box(json: &Value, bin: &[u8], primitive: &Value, read: &mut usize) -> Result<Aabb, String> {
    let accessor = &json["accessors"]
        [index(&primitive["attributes"]["POSITION"]).ok_or("a mesh has no POSITION")?];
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
    let view = &json["bufferViews"]
        [index(&accessor["bufferView"]).ok_or("a mesh's positions have no buffer view")?];
    let start = size(&view["byteOffset"], 0)?
        .checked_add(size(&accessor["byteOffset"], 0)?)
        .ok_or(POSITIONS_PAST_DATA)?;
    let stride = size(&view["byteStride"], POSITION_BYTES)?;
    if stride < POSITION_BYTES {
        return Err(format!(
            "a mesh's positions are {stride} bytes apart, and each takes {POSITION_BYTES}"
        ));
    }
    let count = size(&accessor["count"], 0)?;
    let mut out = Aabb::EMPTY;
    if count == 0 {
        return Ok(out);
    }
    // The whole run of positions must sit in the data before one is read.
    let end = (count - 1)
        .checked_mul(stride)
        .and_then(|last| last.checked_add(start))
        .and_then(|last| last.checked_add(POSITION_BYTES))
        .ok_or(POSITIONS_PAST_DATA)?;
    let positions = bin.get(start..end).ok_or(POSITIONS_PAST_DATA)?;
    *read = read.saturating_add(count);
    if *read > MOST_POSITIONS {
        return Err(format!(
            "the GLB's meshes with no bounds hold over {MOST_POSITIONS} positions"
        ));
    }
    for position in positions.chunks(stride) {
        let mut point = [0.0; 3];
        for (slot, word) in point.iter_mut().zip(position.as_chunks::<4>().0) {
            *slot = f64::from(f32::from_bits(u32::from_le_bytes(*word)));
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
    let (json, bin) = chunks(bytes)?;
    tree(&json, bin)
}

/// A GLB's JSON and its binary chunk, or why they cannot be read.
fn chunks(bytes: &[u8]) -> Result<(Value, &[u8]), String> {
    if bytes.get(0..4) != Some(b"glTF") {
        return Err("not a GLB".into());
    }
    const ENDS_IN_JSON: &str = "the GLB ends in its JSON";
    const ENDS_IN_DATA: &str = "the GLB ends in its data";
    let json_length = u32_at(bytes, 12).ok_or("the GLB ends in its header")?;
    let json_end = usize::try_from(json_length)
        .ok()
        .and_then(|length| length.checked_add(20))
        .ok_or(ENDS_IN_JSON)?;
    let json_bytes = bytes.get(20..json_end).ok_or(ENDS_IN_JSON)?;
    let json: Value = serde_json::from_slice(json_bytes).map_err(|e| e.to_string())?;
    let bin = match u32_at(bytes, json_end) {
        Some(length) => {
            let bin_start = json_end.checked_add(8).ok_or(ENDS_IN_DATA)?;
            let bin_end = usize::try_from(length)
                .ok()
                .and_then(|length| length.checked_add(bin_start))
                .ok_or(ENDS_IN_DATA)?;
            bytes.get(bin_start..bin_end).ok_or(ENDS_IN_DATA)?
        }
        None => &[],
    };
    Ok((json, bin))
}

/// The model the nodes of a GLB's `json` draw, with `bin` its data.
fn tree(json: &Value, bin: &[u8]) -> Result<Model, String> {
    let written: &[Value] = json["nodes"].as_array().map_or(&[], Vec::as_slice);
    let scene = &json["scenes"][index(&json["scene"]).unwrap_or(0)];
    let roots: Vec<usize> = scene["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(index)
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

    // GLTFLoader names the scene first, then each node as it reaches it, the root first and then
    // each node before its children. Each mesh it then names as it loads it, after every node.
    let mut names = Names::default();
    if let Some(name) = scene["name"].as_str().filter(|n| !n.is_empty()) {
        names.unique(name);
    }
    let mut order = Vec::new();
    let mut stack = vec![(root, 1)];
    let mut seen = vec![false; written.len()];
    while let Some((at, level)) = stack.pop() {
        if at >= written.len() {
            return Err(format!("a node names node {at}, which the GLB lacks"));
        }
        if std::mem::replace(&mut seen[at], true) {
            return Err(format!("node {at} sits under two nodes"));
        }
        if level > MOST_LEVELS {
            return Err(format!(
                "the GLB nests its nodes over {MOST_LEVELS} levels deep"
            ));
        }
        order.push(at);
        let children: Vec<usize> = written[at]["children"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(index)
            .collect();
        stack.extend(children.iter().rev().map(|&child| (child, level + 1)));
    }
    // Count what the model draws before building any of it.
    let mut drawn = order.len();
    for &at in &order {
        let primitives = index(&written[at]["mesh"])
            .and_then(|m| json["meshes"][m]["primitives"].as_array())
            .map_or(0, Vec::len);
        if primitives > 1 {
            drawn = drawn.saturating_add(primitives);
        }
        if drawn > MOST_NODES {
            return Err(format!("the GLB draws over {MOST_NODES} nodes and meshes"));
        }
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
    // Each mesh's primitive names and boxes, made once however many nodes draw it.
    let mut meshes = std::collections::BTreeMap::<u64, (Vec<String>, Vec<Aabb>)>::new();
    let mut read = 0;
    // Per node, the meshes three draws as its children when its mesh has several primitives.
    let mut extra: Vec<Vec<Extra>> = vec![Vec::new(); written.len()];
    for (at, node) in written.iter().enumerate() {
        nodes.push(Node {
            name: node_names[at].clone(),
            local: local(node),
            children: node["children"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(index)
                .collect(),
            meshes: Vec::new(),
            primitives: Vec::new(),
        });
    }
    for &at in &order {
        let Some(mesh) = written[at]["mesh"].as_u64() else {
            continue;
        };
        let mesh_def = index(&written[at]["mesh"]).map_or(&Value::Null, |m| &json["meshes"][m]);
        let primitives: &[Value] = mesh_def["primitives"].as_array().map_or(&[], Vec::as_slice);
        let (given, boxes) = match meshes.entry(mesh) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let base = mesh_def["name"]
                    .as_str()
                    .map_or_else(|| format!("mesh_{mesh}"), String::from);
                let given = primitives.iter().map(|_| names.unique(&base)).collect();
                let boxes = primitives
                    .iter()
                    .map(|primitive| mesh_box(json, bin, primitive, &mut read))
                    .collect::<Result<Vec<_>, _>>()?;
                entry.insert((given, boxes))
            }
        };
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
            nodes[at].meshes.clone_from(boxes);
            nodes[at].primitives = vec![(mesh_index(mesh), 0)];
        } else {
            // The node is a group of one mesh per primitive.
            for (k, (name, &mesh_box)) in given.iter().zip(boxes.iter()).enumerate() {
                extra[at].push((format!("{name}{suffix}"), mesh_box, (mesh_index(mesh), k)));
            }
        }
    }
    for (at, meshes) in extra.into_iter().enumerate() {
        // Three adds a group's meshes before the node's children.
        let mut children = Vec::new();
        for (name, mesh_box, primitive) in meshes {
            children.push(nodes.len());
            nodes.push(Node {
                name,
                local: M4::IDENTITY,
                children: Vec::new(),
                meshes: vec![mesh_box],
                primitives: vec![primitive],
            });
        }
        children.append(&mut nodes[at].children);
        nodes[at].children = children;
    }
    let body = nodes[root].children.clone();
    Ok(Model { nodes, body })
}

/// The most values a model's drawn meshes may hold, its positions, normals and indices counted
/// each time one is read and again for each further node that draws the mesh, as a drawing
/// copies the mesh for each node. So a small GLB whose accessors share a long run of data, or
/// whose nodes share a mesh, cannot grow the reader or a drawing without bound. The catalog's
/// largest model, breadboard-830, draws 213,204.
const MOST_VALUES: usize = 10_000_000;

/// Adds `values` to `read`, or says the model holds too many.
fn add_values(read: &mut usize, values: usize) -> Result<(), String> {
    *read = read.saturating_add(values);
    if *read > MOST_VALUES {
        return Err(format!(
            "the GLB's drawn meshes hold over {MOST_VALUES} values"
        ));
    }
    Ok(())
}

/// One primitive of a mesh, as a drawing reads it.
#[derive(Clone, Debug)]
pub struct Primitive {
    pub positions: Vec<[f32; 3]>,
    /// One per position, or empty when the GLB gives none.
    pub normals: Vec<[f32; 3]>,
    /// Three per triangle, each naming a position.
    pub indices: Vec<u32>,
    /// The GLB's material index.
    pub material: Option<usize>,
}

/// A model with the geometry of each mesh its nodes draw, by the GLB's mesh index and the
/// primitive's index in it, and the GLB's materials as written.
pub(crate) struct Geometry {
    pub(crate) model: Model,
    pub(crate) primitives: std::collections::BTreeMap<(usize, usize), Primitive>,
    pub(crate) materials: Vec<Value>,
}

/// Reads `bytes` as [`read`] does, and then the geometry of each mesh the model's nodes draw,
/// or says why it cannot. A mesh no node draws is not read, and a mesh several nodes draw is
/// read once and counted for each.
pub(crate) fn read_geometry(url: &str, bytes: &[u8]) -> Result<Geometry, String> {
    geometry(bytes).map_err(|why| format!("{url}: {why}"))
}

fn geometry(bytes: &[u8]) -> Result<Geometry, String> {
    let (json, bin) = chunks(bytes)?;
    let model = tree(&json, bin)?;
    let mut read = 0;
    let mut primitives: std::collections::BTreeMap<_, Primitive> =
        std::collections::BTreeMap::new();
    for node in &model.nodes {
        for &(mesh, k) in &node.primitives {
            if let Some(drawn) = primitives.get(&(mesh, k)) {
                add_values(
                    &mut read,
                    3 * (drawn.positions.len() + drawn.normals.len()) + drawn.indices.len(),
                )?;
                continue;
            }
            let primitive = &json["meshes"][mesh]["primitives"][k];
            primitives.insert((mesh, k), read_primitive(&json, bin, primitive, &mut read)?);
        }
    }
    let materials = json["materials"].as_array().cloned().unwrap_or_default();
    Ok(Geometry {
        model,
        primitives,
        materials,
    })
}

/// Why an accessor cannot be read.
const VALUES_PAST_DATA: &str = "an accessor runs past the GLB's data";

fn read_primitive(
    json: &Value,
    bin: &[u8],
    primitive: &Value,
    read: &mut usize,
) -> Result<Primitive, String> {
    if primitive["mode"].as_u64().unwrap_or(4) != 4 {
        return Err("a primitive is not triangles".into());
    }
    let triples = |values: Vec<f32>| -> Vec<[f32; 3]> {
        values
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| [c[0], c[1], c[2]])
            .collect()
    };
    let attributes = &primitive["attributes"];
    let at = index(&attributes["POSITION"]).ok_or("a mesh has no POSITION")?;
    let positions = triples(accessor(json, bin, at, Some(3), read)?);
    let normals = match index(&attributes["NORMAL"]) {
        Some(at) => triples(accessor(json, bin, at, Some(3), read)?),
        None => Vec::new(),
    };
    if !normals.is_empty() && normals.len() != positions.len() {
        return Err("a mesh has a normal count other than its position count".into());
    }
    let indices: Vec<u32> = match index(&primitive["indices"]) {
        Some(at) => {
            let kind = json["accessors"][at]["componentType"].as_u64();
            if !matches!(kind, Some(5121 | 5123 | 5125)) {
                return Err("an index accessor's type is not read".into());
            }
            // Each index is a whole number below 2^32, which an f32 holds only below 2^24, so
            // the indices are read as words.
            accessor_words(json, bin, at, read)?
        }
        None => (0..u32::try_from(positions.len()).map_err(|_| VALUES_PAST_DATA)?).collect(),
    };
    if indices.iter().any(|&i| i as usize >= positions.len()) || !indices.len().is_multiple_of(3) {
        return Err("a mesh's indices name no position".into());
    }
    Ok(Primitive {
        positions,
        normals,
        indices,
        material: index(&primitive["material"]),
    })
}

/// Where an accessor's values sit in `bin`: the bytes of its first to its last element, how
/// many elements, its components and their size, and the bytes from one element to the next.
/// Every element sits in the data, and `read` has counted them, before one is read.
struct Run<'b> {
    bytes: &'b [u8],
    count: usize,
    comps: usize,
    size: usize,
    stride: usize,
    kind: u64,
}

fn run<'b>(
    json: &Value,
    bin: &'b [u8],
    at: usize,
    want: Option<usize>,
    tight: bool,
    read: &mut usize,
) -> Result<Run<'b>, String> {
    let a = &json["accessors"][at];
    if a.is_null() {
        return Err(format!(
            "an accessor names accessor {at}, which the GLB lacks"
        ));
    }
    let comps = match a["type"].as_str() {
        Some("SCALAR") => 1,
        Some("VEC2") => 2,
        Some("VEC3") => 3,
        Some("VEC4") => 4,
        _ => return Err("an accessor's type is not read".into()),
    };
    if let Some(want) = want
        && comps != want
    {
        return Err(format!(
            "an accessor has {comps} components, and {want} are read"
        ));
    }
    let kind = a["componentType"].as_u64().unwrap_or(0);
    let size = match kind {
        5126 | 5125 => 4,
        5123 | 5122 => 2,
        5121 | 5120 => 1,
        _ => return Err(format!("component type {kind} is not read")),
    };
    let element = comps * size;
    let view =
        &json["bufferViews"][index(&a["bufferView"]).ok_or("an accessor has no buffer view")?];
    if view.is_null() {
        return Err("an accessor's buffer view is missing".into());
    }
    let start = size_of(&view["byteOffset"])?
        .checked_add(size_of(&a["byteOffset"])?)
        .ok_or(VALUES_PAST_DATA)?;
    // Indices sit packed, as glTF has them, whatever stride their view gives.
    let stride = match view["byteStride"].as_u64() {
        Some(_) if !tight => size_of(&view["byteStride"])?,
        _ => element,
    };
    if stride < element {
        return Err(format!(
            "an accessor's elements are {stride} bytes apart, and each takes {element}"
        ));
    }
    let count = size_of(&a["count"])?;
    let bytes = if count == 0 {
        &[][..]
    } else {
        let end = (count - 1)
            .checked_mul(stride)
            .and_then(|last| last.checked_add(start))
            .and_then(|last| last.checked_add(element))
            .ok_or(VALUES_PAST_DATA)?;
        bin.get(start..end).ok_or(VALUES_PAST_DATA)?
    };
    add_values(read, count.saturating_mul(comps))?;
    Ok(Run {
        bytes,
        count,
        comps,
        size,
        stride,
        kind,
    })
}

/// `value` as a byte offset, stride or count, 0 when the GLB leaves it out.
fn size_of(value: &Value) -> Result<usize, &'static str> {
    match value.as_u64() {
        Some(n) => usize::try_from(n).map_err(|_| VALUES_PAST_DATA),
        None if value.is_null() => Ok(0),
        None => Err("an accessor's offset, stride or count is not a whole number"),
    }
}

impl Run<'_> {
    /// Each component's bytes, element by element.
    fn components(&self) -> impl Iterator<Item = &[u8]> {
        (0..self.count).flat_map(move |k| {
            let at = k * self.stride;
            (0..self.comps).map(move |c| &self.bytes[at + c * self.size..at + (c + 1) * self.size])
        })
    }
}

/// The values of accessor `at` as floats, with `want` components each when it is given.
fn accessor(
    json: &Value,
    bin: &[u8],
    at: usize,
    want: Option<usize>,
    read: &mut usize,
) -> Result<Vec<f32>, String> {
    let run = run(json, bin, at, want, false, read)?;
    let kind = run.kind;
    Ok(run
        .components()
        .map(|s| match kind {
            5126 => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
            5125 => u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32,
            5123 => f32::from(u16::from_le_bytes([s[0], s[1]])),
            5122 => f32::from(i16::from_le_bytes([s[0], s[1]])),
            5121 => f32::from(s[0]),
            _ => f32::from(s[0] as i8),
        })
        .collect())
}

/// The values of the scalar accessor `at` as unsigned words.
fn accessor_words(
    json: &Value,
    bin: &[u8],
    at: usize,
    read: &mut usize,
) -> Result<Vec<u32>, String> {
    let run = run(json, bin, at, Some(1), true, read)?;
    Ok(run
        .components()
        .map(|s| match s.len() {
            4 => u32::from_le_bytes([s[0], s[1], s[2], s[3]]),
            2 => u32::from(u16::from_le_bytes([s[0], s[1]])),
            _ => u32::from(s[0]),
        })
        .collect())
}
