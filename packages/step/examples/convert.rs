//! Reads a STEP file and prints what it measures, as JSON. With a second path it also writes
//! the GLB there.
//!
//! Usage: convert <file.step> [<out.glb>] [--chord <mm>] [--angle <radians>] [--faces]
//!
//! `--faces` prints a line for each face instead: its number, area, middle and open edges.
#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use orbe_step::math::V3;
use orbe_step::{Model, Options, glb, read};

fn main() {
    let mut options = Options::default();
    let mut paths = Vec::new();
    let mut faces = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut number = || args.next().and_then(|n| n.parse::<f64>().ok());
        match a.as_str() {
            "--chord" => options.chord = number(),
            "--angle" => options.angle = number().unwrap_or(options.angle),
            "--faces" => faces = true,
            _ => paths.push(a),
        }
    }
    let Some(path) = paths.first() else {
        eprintln!("usage: convert <file.step> [<out.glb>] [--chord <mm>] [--angle <radians>]");
        std::process::exit(2);
    };
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{path}: {e}");
            std::process::exit(2);
        }
    };
    let start = Instant::now();
    let model = match read(&bytes, &options) {
        Ok(m) => m,
        Err(e) => {
            println!("{{\"ok\":false,\"error\":{:?}}}", e.to_string());
            return;
        }
    };
    let read_s = start.elapsed().as_secs_f64();
    let start = Instant::now();
    let out = glb::write(&model);
    let write_s = start.elapsed().as_secs_f64();
    if let Some(to) = paths.get(1)
        && let Err(e) = std::fs::write(to, &out)
    {
        eprintln!("{to}: {e}");
        std::process::exit(2);
    }
    if faces {
        print_faces(&model);
        return;
    }
    let m = model.measure();
    let mut colours: BTreeMap<String, f64> = BTreeMap::new();
    for (i, at, over) in model.placed() {
        for b in model.nodes[i]
            .shape
            .iter()
            .flat_map(|s| &model.shapes[*s].bodies)
        {
            for f in &b.faces {
                let area: f64 = f
                    .mesh
                    .triangles
                    .iter()
                    .map(|t| {
                        let [p, q, r] =
                            t.map(|i| at.point(b.points[f.mesh.points[i as usize] as usize]));
                        (q - p).cross(r - p).len() / 2.0
                    })
                    .sum();
                let key = over.or(f.colour).map_or("None".into(), |c| {
                    format!("{:.3} {:.3} {:.3}", c[0], c[1], c[2])
                });
                *colours.entry(key).or_default() += area;
            }
        }
    }
    let json = |s: &str| {
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '"' | '\\' => out.extend(['\\', c]),
                c if (c as u32) < 0x20 => out.push(' '),
                c => out.push(c),
            }
        }
        out + "\""
    };
    let names: BTreeSet<&str> = model
        .nodes
        .iter()
        .filter(|n| n.shape.is_some())
        .map(|n| n.name.as_str())
        .collect();
    let list = |v: V3| format!("{},{},{}", v.x, v.y, v.z);
    println!(
        "{{\"ok\":true,\"volume\":{},\"area\":{},\"centroid\":[{}],\"bbox\":[{},{}],\"triangles\":{},\"solids\":{},\"open_edges\":{},\"open_solid_edges\":{},\"nodes\":{},\"names\":[{}],\"colors\":{:?},\"warnings\":[{}],\"read_s\":{read_s},\"write_s\":{write_s},\"glb_bytes\":{},\"per_solid\":[{}]}}",
        m.volume,
        m.area,
        list(m.centre),
        list(m.bounds.min),
        list(m.bounds.max),
        m.triangles,
        m.solids,
        m.open_edges,
        m.open_solid_edges,
        model.nodes.len(),
        names.into_iter().map(json).collect::<Vec<_>>().join(","),
        colours,
        model
            .warnings
            .iter()
            .map(|w| json(w))
            .collect::<Vec<_>>()
            .join(","),
        out.len(),
        m.each
            .iter()
            .take(3000)
            .map(|(v, c)| format!("[{v},{}]", list(*c)))
            .collect::<Vec<_>>()
            .join(",")
    );
}

fn print_faces(model: &Model) {
    for (i, at, _) in model.placed() {
        for b in model.nodes[i]
            .shape
            .iter()
            .flat_map(|s| &model.shapes[*s].bodies)
        {
            let sides = |f: &orbe_step::Face| -> Vec<(u32, u32)> {
                f.mesh
                    .triangles
                    .iter()
                    .flat_map(|t| {
                        let [a, b, c] = t.map(|i| f.mesh.points[i as usize]);
                        [(a, b), (b, c), (c, a)]
                    })
                    .collect()
            };
            let mut net: BTreeMap<(u32, u32), i32> = BTreeMap::new();
            for (p, q) in b.faces.iter().flat_map(sides) {
                *net.entry((p.min(q), p.max(q))).or_default() += if p < q { 1 } else { -1 };
            }
            for f in &b.faces {
                let open = sides(f)
                    .iter()
                    .filter(|(p, q)| net[&(*p.min(q), *p.max(q))] != 0)
                    .count();
                let (mut area, mut middle) = (0.0, V3::default());
                for t in &f.mesh.triangles {
                    let [p, q, r] =
                        t.map(|i| at.point(b.points[f.mesh.points[i as usize] as usize]));
                    let a = (q - p).cross(r - p).len() / 2.0;
                    area += a;
                    middle = middle + (p + q + r) * (a / 3.0);
                }
                let c = middle * (1.0 / area.max(1e-300));
                println!("{} {area} {} {} {} {open}", f.number, c.x, c.y, c.z);
            }
        }
    }
}
