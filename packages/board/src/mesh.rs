//! A board's 3D model as a GLB: the body with its outline, copper and pads on each side, drills
//! as dark discs, and the lines printed on it. Flat faces, one mesh for each colour.

use serde_json::{Value, json};

use crate::{Board, P, Pad, Shape, Track, far};

#[derive(Default)]
struct Mesh {
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
    /// A drill's own frame, one at its wall, so a viewer can draw the wall behind its flat disc.
    uv: Vec<[f32; 2]>,
    idx: Vec<u32>,
}

impl Mesh {
    /// A flat face at height `z`, from a counterclockwise edge, that faces up or down.
    fn face(&mut self, edge: &[P], z: f64, up: bool) {
        let base = self.pos.len() as u32;
        let n = if up { 1.0 } else { -1.0 };
        self.pos
            .extend(edge.iter().map(|p| [p[0] as f32, p[1] as f32, z as f32]));
        self.nrm.extend(edge.iter().map(|_| [0.0, 0.0, n]));
        for [a, b, c] in triangles(edge) {
            let (b, c) = if up { (b, c) } else { (c, b) };
            self.idx.extend([base + a, base + b, base + c]);
        }
    }

    fn drill(&mut self, at: P, wide: f64, z: f64, up: bool) {
        self.face(&disc(at, wide), z, up);
        let near = disc([0.0, 0.0], 2.0);
        self.uv
            .extend(near.iter().map(|p| [p[0] as f32, p[1] as f32]));
    }

    fn wall(&mut self, edge: &[P], low: f64, high: f64) {
        for (k, a) in edge.iter().enumerate() {
            let b = edge[(k + 1) % edge.len()];
            let long = far(*a, b).max(1e-9);
            let n = [
                ((b[1] - a[1]) / long) as f32,
                ((a[0] - b[0]) / long) as f32,
                0.0,
            ];
            let base = self.pos.len() as u32;
            for (p, z) in [(*a, low), (b, low), (b, high), (*a, high)] {
                self.pos.push([p[0] as f32, p[1] as f32, z as f32]);
                self.nrm.push(n);
            }
            self.idx
                .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
}

fn cross(a: P, b: P, c: P) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// The triangles of a simple polygon, by clipping ears. An edge that crosses itself gives fewer.
fn triangles(edge: &[P]) -> Vec<[u32; 3]> {
    let area: f64 = (1..edge.len().max(2) - 1)
        .map(|k| cross(edge[0], edge[k], edge[k + 1]))
        .sum();
    let mut left: Vec<usize> = (0..edge.len()).collect();
    if area < 0.0 {
        left.reverse();
    }
    let mut out = Vec::with_capacity(edge.len());
    let mut at = 0;
    let mut stuck = 0;
    while left.len() > 2 && stuck <= left.len() {
        let n = left.len();
        let [i, j, k] = [left[(at + n - 1) % n], left[at % n], left[(at + 1) % n]];
        let (a, b, c) = (edge[i], edge[j], edge[k]);
        let turn = cross(a, b, c);
        let holds = |&p: &usize| {
            let q = edge[p];
            q != a
                && q != b
                && q != c
                && cross(a, b, q) >= 0.0
                && cross(b, c, q) >= 0.0
                && cross(c, a, q) >= 0.0
        };
        if turn.abs() < 1e-12 || (turn > 0.0 && !left.iter().any(holds)) {
            if turn > 0.0 {
                out.push([i as u32, j as u32, k as u32]);
            }
            left.remove(at % n);
            at %= left.len().max(1);
            stuck = 0;
        } else {
            at = (at + 1) % n;
            stuck += 1;
        }
    }
    out
}

fn capsule(t: &Track) -> Vec<P> {
    let (dx, dy) = (t.to[0] - t.from[0], t.to[1] - t.from[1]);
    let long = far(t.from, t.to);
    let pad = Pad {
        print: None,
        name: String::new(),
        at: [(t.from[0] + t.to[0]) / 2.0, (t.from[1] + t.to[1]) / 2.0],
        size: [long + t.width, t.width],
        angle: libm::atan2(dy, dx).to_degrees(),
        shape: Shape::Round,
        drill: None,
        layers: Vec::new(),
        net: None,
        function: None,
    };
    pad.edge(0.0)
}

fn disc(at: P, wide: f64) -> Vec<P> {
    let half = wide / 2.0;
    (0..10)
        .map(|k| f64::from(k) * std::f64::consts::TAU / 10.0)
        .map(|a| [at[0] + half * libm::cos(a), at[1] + half * libm::sin(a)])
        .collect()
}

/// An sRGB hex colour as glTF's linear one.
fn linear(hex: &str) -> [f64; 4] {
    let part = |k: usize| {
        let c = f64::from(u8::from_str_radix(&hex[k..k + 2], 16).unwrap_or(0)) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            libm::pow((c + 0.055) / 1.055, 2.4)
        }
    };
    [part(1), part(3), part(5), 1.0]
}

/// How far each layer of colour stands off the one below, in mm, so none flickers.
const LIFT: f64 = 0.04;

pub fn glb(board: &Board) -> Vec<u8> {
    let (mut body, mut side_, mut copper, mut tin, mut dark, mut silk) = (
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
        Mesh::default(),
    );
    let top = board.thickness;
    body.face(&board.outline, top, true);
    body.face(&board.outline, 0.0, false);
    side_.wall(&board.outline, 0.0, top);
    let hole_board = board.prints.is_empty();
    for (side, up) in [("F", true), ("B", false)] {
        let layer = format!("{side}.Cu");
        let z = |lift: f64| if up { top + lift * LIFT } else { -lift * LIFT };
        for fill in board
            .fills
            .iter()
            .filter(|f| f.layer == layer && f.edge.len() > 2)
        {
            copper.face(&fill.edge, z(1.0), up);
        }
        for track in board.tracks.iter().filter(|t| t.layer == layer) {
            copper.face(&capsule(track), z(1.0), up);
        }
        for via in &board.vias {
            copper.face(&disc(via.0, via.1), z(1.5), up);
            dark.drill(via.0, via.1 * 0.5, z(3.0), up);
        }
        for pad in board.pads.iter().filter(|p| p.on(&layer)) {
            let onto = if hole_board { &mut copper } else { &mut tin };
            onto.face(&pad.edge(0.0), z(2.0), up);
        }
        for line in board.silk.iter().filter(|t| t.layer == side) {
            silk.face(&capsule(line), z(2.0), up);
        }
        let holes = board.pads.iter().filter_map(|p| Some((p.at, p.drill?)));
        for (at, wide) in holes.chain(board.drills.iter().copied()) {
            dark.drill(at, wide, z(3.0), up);
        }
    }
    let looks = [
        ("board", body, board.look.body, 0.0, 0.7),
        (
            "edge",
            side_,
            if hole_board { "#a9803f" } else { "#b9ab78" },
            0.0,
            0.8,
        ),
        (
            "copper",
            copper,
            board.look.copper,
            if hole_board { 0.6 } else { 0.0 },
            0.5,
        ),
        ("pads", tin, "#c8c3b4", 0.7, 0.35),
        ("silk", silk, "#f2f2ec", 0.0, 0.8),
        ("holes", dark, "#1a1714", 0.0, 0.9),
    ];
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut accessors) = (Vec::new(), Vec::new());
    let (mut meshes, mut nodes, mut materials) = (Vec::new(), Vec::new(), Vec::new());
    for (name, mesh, colour, metallic, roughness) in looks {
        if mesh.idx.is_empty() {
            continue;
        }
        let mut add = |bytes: Vec<u8>, mut accessor: Value| {
            views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() }));
            bin.extend(bytes);
            accessor["bufferView"] = json!(views.len() - 1);
            accessors.push(accessor);
            accessors.len() - 1
        };
        let metres = |p: &[f32; 3]| p.map(|v| v / 1000.0);
        let floats = |v: &[[f32; 3]]| v.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let pos: Vec<[f32; 3]> = mesh.pos.iter().map(metres).collect();
        let edge = |pick: fn(f32, f32) -> f32, from: f32| {
            [0, 1, 2].map(|k| pos.iter().map(|p| p[k]).fold(from, pick))
        };
        let count = pos.len();
        let position = add(
            floats(&pos),
            json!({ "componentType": 5126, "count": count, "type": "VEC3",
                "min": edge(f32::min, f32::MAX), "max": edge(f32::max, f32::MIN) }),
        );
        let normal = add(
            floats(&mesh.nrm),
            json!({ "componentType": 5126, "count": count, "type": "VEC3" }),
        );
        let index = add(
            mesh.idx.iter().flat_map(|i| i.to_le_bytes()).collect(),
            json!({ "componentType": 5125, "count": mesh.idx.len(), "type": "SCALAR" }),
        );
        let mut attributes = json!({ "POSITION": position, "NORMAL": normal });
        if !mesh.uv.is_empty() {
            let bytes = mesh
                .uv
                .iter()
                .flatten()
                .flat_map(|f| f.to_le_bytes())
                .collect();
            let uv = add(
                bytes,
                json!({ "componentType": 5126, "count": count, "type": "VEC2" }),
            );
            attributes["TEXCOORD_0"] = json!(uv);
        }
        materials.push(json!({ "name": name, "pbrMetallicRoughness": {
            "baseColorFactor": linear(colour), "metallicFactor": metallic, "roughnessFactor": roughness } }));
        meshes.push(json!({ "name": name, "primitives": [{
            "attributes": attributes,
            "indices": index, "material": materials.len() - 1 }] }));
        nodes.push(json!({ "name": name, "mesh": meshes.len() - 1 }));
    }
    let children: Vec<usize> = (0..nodes.len()).collect();
    let half = std::f64::consts::FRAC_1_SQRT_2;
    nodes
        .push(json!({ "name": "root", "rotation": [-half, 0.0, 0.0, half], "children": children }));
    let head = json!({
        "asset": { "version": "2.0", "generator": "orbe-board" },
        "scene": 0, "scenes": [{ "nodes": [nodes.len() - 1] }],
        "nodes": nodes, "meshes": meshes, "materials": materials,
        "accessors": accessors, "bufferViews": views, "buffers": [{ "byteLength": bin.len() }],
    });
    let mut text = head.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut out = Vec::new();
    let word = |v: usize| (v as u32).to_le_bytes();
    out.extend(b"glTF");
    out.extend(word(2));
    out.extend(word(12 + 8 + text.len() + 8 + bin.len()));
    out.extend(word(text.len()));
    out.extend(b"JSON");
    out.extend(text);
    out.extend(word(bin.len()));
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_polygon_with_a_notch_keeps_its_area() {
        let edge = [[0.0, 0.0], [4.0, 0.0], [4.0, 3.0], [2.0, 1.0], [0.0, 3.0]];
        let area: f64 = triangles(&edge)
            .iter()
            .map(|t| {
                cross(
                    edge[t[0] as usize],
                    edge[t[1] as usize],
                    edge[t[2] as usize],
                ) / 2.0
            })
            .sum();
        assert!((area - 8.0).abs() < 1e-9, "{area}");
    }
}
