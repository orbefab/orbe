//! Writes a model as a GLB, the binary form of glTF 2.0.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::{Colour, Model};

/// The colour of a face the file gives none.
const PLAIN: Colour = [0.75, 0.75, 0.75, 1.0];

/// The light a screen value stands for, as glTF keeps colours.
fn linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        libm::pow((c + 0.055) / 1.055, 2.4)
    }
}

fn text(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Joins what each entry writes with commas.
fn joined<T>(items: impl IntoIterator<Item = T>, mut each: impl FnMut(T) -> String) -> String {
    let mut out = String::new();
    for i in items {
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(&each(i));
    }
    out
}

#[derive(Default)]
struct Writer {
    bin: Vec<u8>,
    views: Vec<String>,
    accessors: Vec<String>,
    materials: Vec<String>,
    by_colour: BTreeMap<[u64; 4], usize>,
}

impl Writer {
    /// Adds numbers of four bytes each and gives the accessor's number.
    fn numbers(&mut self, words: &[[u8; 4]], points: bool, count: usize, more: &str) -> usize {
        let start = self.bin.len();
        for w in words {
            self.bin.extend_from_slice(w);
        }
        self.views.push(format!(
            "{{\"buffer\":0,\"byteOffset\":{start},\"byteLength\":{},\"target\":{}}}",
            words.len() * 4,
            if points { 34962 } else { 34963 }
        ));
        let (kind, component) = if points {
            ("VEC3", 5126)
        } else {
            ("SCALAR", 5125)
        };
        self.accessors.push(format!(
            "{{\"bufferView\":{},\"componentType\":{component},\"count\":{count},\"type\":\"{kind}\"{more}}}",
            self.views.len() - 1
        ));
        self.accessors.len() - 1
    }

    fn material(&mut self, c: Colour) -> usize {
        let key = c.map(f64::to_bits);
        if let Some(i) = self.by_colour.get(&key) {
            return *i;
        }
        let [r, g, b] = [linear(c[0]), linear(c[1]), linear(c[2])];
        let blend = if c[3] < 1.0 {
            ",\"alphaMode\":\"BLEND\""
        } else {
            ""
        };
        self.materials.push(format!(
            "{{\"pbrMetallicRoughness\":{{\"baseColorFactor\":[{r},{g},{b},{}],\"metallicFactor\":0,\"roughnessFactor\":0.6}}{blend}}}",
            c[3]
        ));
        self.by_colour.insert(key, self.materials.len() - 1);
        self.materials.len() - 1
    }
}

/// The model as a GLB in metres with Y up. Each part is a node with its name, and faces of one
/// colour in a shape are one piece. The numbers inside keep the file's own axes.
pub fn write(model: &Model) -> Vec<u8> {
    let mut w = Writer::default();
    // A shape used in another colour is another mesh.
    let mut meshes: Vec<String> = Vec::new();
    let mut by_use: BTreeMap<(usize, Option<[u64; 4]>), usize> = BTreeMap::new();
    let mut mesh_of: BTreeMap<usize, usize> = BTreeMap::new();
    for (node, _, colour) in model.placed() {
        let Some(shape) = model.nodes[node].shape else {
            continue;
        };
        let key = (shape, colour.map(|c| c.map(f64::to_bits)));
        let mesh = *by_use.entry(key).or_insert_with(|| {
            meshes.push(mesh(&mut w, model, shape, colour));
            meshes.len() - 1
        });
        mesh_of.insert(node, mesh);
    }
    let nodes = joined(model.nodes.iter().enumerate(), |(i, n)| {
        let mut s = format!("{{\"name\":{}", text(&n.name));
        if let Some(m) = mesh_of.get(&i) {
            let _ = write!(s, ",\"mesh\":{m}");
        }
        if !n.children.is_empty() {
            let _ = write!(
                s,
                ",\"children\":[{}]",
                joined(&n.children, |c| c.to_string())
            );
        }
        if !n.placement.is_identity() {
            let p = &n.placement;
            let cells = [(p.x, 0), (p.y, 0), (p.z, 0), (p.o, 1)];
            let m = joined(cells, |(c, w)| format!("{},{},{},{w}", c.x, c.y, c.z));
            let _ = write!(s, ",\"matrix\":[{m}]");
        }
        s.push('}');
        s
    });
    // The top node turns Z up into Y up and millimetres into metres.
    let mut json = format!(
        "{{\"asset\":{{\"version\":\"2.0\"}},\"scene\":0,\"scenes\":[{{\"nodes\":[{}]}}],\"nodes\":[{nodes}{}{{\"name\":\"step\",\"children\":[{}],\"matrix\":[0.001,0,0,0,0,0,-0.001,0,0,0.001,0,0,0,0,0,1]}}]",
        model.nodes.len(),
        if model.nodes.is_empty() { "" } else { "," },
        joined(&model.roots, |r| r.to_string()),
    );
    for (name, list) in [
        ("meshes", &meshes),
        ("materials", &w.materials),
        ("accessors", &w.accessors),
        ("bufferViews", &w.views),
    ] {
        if !list.is_empty() {
            let _ = write!(json, ",\"{name}\":[{}]", list.join(","));
        }
    }
    if !w.bin.is_empty() {
        let _ = write!(json, ",\"buffers\":[{{\"byteLength\":{}}}]", w.bin.len());
    }
    json.push('}');
    while !json.len().is_multiple_of(4) {
        json.push(' ');
    }
    let bin = if w.bin.is_empty() { 0 } else { w.bin.len() + 8 };
    let mut out = Vec::with_capacity(20 + json.len() + bin);
    out.extend_from_slice(b"glTF");
    for n in [2, 20 + json.len() + bin, json.len()] {
        out.extend_from_slice(&(n as u32).to_le_bytes());
    }
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(json.as_bytes());
    if !w.bin.is_empty() {
        out.extend_from_slice(&(w.bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.append(&mut w.bin);
    }
    out
}

fn mesh(w: &mut Writer, model: &Model, shape: usize, colour: Option<Colour>) -> String {
    let shape = &model.shapes[shape];
    // The faces of each colour, in the order the colours come.
    let mut groups: Vec<(Colour, Vec<(usize, usize)>)> = Vec::new();
    for (i, b) in shape.bodies.iter().enumerate() {
        for (j, f) in b.faces.iter().enumerate() {
            let c = colour.or(f.colour).unwrap_or(PLAIN);
            match groups.iter_mut().find(|g| g.0 == c) {
                Some(g) => g.1.push((i, j)),
                None => groups.push((c, vec![(i, j)])),
            }
        }
    }
    let parts = joined(groups, |(c, faces)| {
        let (mut at, mut normals, mut index) = (Vec::new(), Vec::new(), Vec::new());
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for (i, j) in faces {
            let b = &shape.bodies[i];
            let m = &b.faces[j].mesh;
            let base = (at.len() / 3) as u32;
            for (p, n) in m.points.iter().zip(&m.normals) {
                let p = b.points[*p as usize].array().map(|v| v as f32);
                for a in 0..3 {
                    lo[a] = lo[a].min(p[a]);
                    hi[a] = hi[a].max(p[a]);
                    at.push(p[a].to_le_bytes());
                    normals.push(n[a].to_le_bytes());
                }
            }
            for t in &m.triangles {
                index.extend(t.map(|i| (base + i).to_le_bytes()));
            }
        }
        if index.is_empty() {
            return String::new();
        }
        let count = at.len() / 3;
        let list = |v: [f32; 3]| joined(v, |c| c.to_string());
        let more = format!(",\"min\":[{}],\"max\":[{}]", list(lo), list(hi));
        let at = w.numbers(&at, true, count, &more);
        let normals = w.numbers(&normals, true, count, "");
        let faces = w.numbers(&index, false, index.len(), "");
        let material = w.material(c);
        format!(
            "{{\"attributes\":{{\"POSITION\":{at},\"NORMAL\":{normals}}},\"indices\":{faces},\"material\":{material}}}"
        )
    });
    format!(
        "{{\"name\":{},\"primitives\":[{parts}]}}",
        text(&shape.name)
    )
}
