//! Prototype only: the render spike's scene build (scene.rs, glb.rs, math.rs), compiled into
//! orbe-session so orbe-wasm can call it, to measure the WASM growth of a Rust scene build.
#![allow(clippy::all, clippy::pedantic, clippy::disallowed_types, clippy::disallowed_methods, dead_code, unused)]
pub mod glb;
pub mod math;
pub mod scene;

use std::collections::HashMap;

/// Builds `scene` and `frame` messages with the GLBs given, and returns a short summary so
/// nothing the build does is dead code.
pub fn probe(scene: &str, frame: &str, names: &[String], glbs: &[u8], lens: &[u32]) -> String {
    let scene: serde_json::Value = serde_json::from_str(scene).unwrap_or_default();
    let frame: serde_json::Value = serde_json::from_str(frame).unwrap_or_default();
    let mut models = HashMap::new();
    let mut at = 0usize;
    for (name, len) in names.iter().zip(lens) {
        let end = at + *len as usize;
        models.insert(name.clone(), glb::parse(&glbs[at..end.min(glbs.len())]));
        at = end;
    }
    let built = scene::build(&scene, &frame, &models);
    let mut sum = 0.0f64;
    for m in &built.meshes {
        for p in &m.pos {
            sum += f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2]);
        }
        sum += f64::from(m.mat.base[0]) + f64::from(m.mat.emissive[1]);
        sum += m.idx.len() as f64;
    }
    for b in built.boxes.iter().chain(&built.drawn) {
        sum += b.min.x + b.max.z;
    }
    format!(
        "{} meshes {} errors {} tops {} ends {} parts {sum}",
        built.meshes.len(),
        built.errors.len(),
        built.tops.len(),
        built.wire_ends.len(),
        built.parts.len()
    )
}
