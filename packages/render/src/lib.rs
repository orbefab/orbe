//! Draws a picture of a scene as the viewer shows it: the session's `scene` and `frame`
//! messages and the parts' models in, a PNG out. It runs on the CPU in plain Rust, so `orbe
//! render`, the build sheet and the catalog's card pictures need no browser and no GPU, and the
//! same scene gives the same bytes on every machine.
//!
//! Only `orbe` itself uses this crate. The page in a browser draws with three.js, so the
//! renderer stays out of the WASM the site loads.

// Pixel and colour arithmetic reads best indexed by channel.
#![allow(clippy::needless_range_loop)]

mod camera;
mod draw;
mod label;
mod math;
mod model;
mod png;
mod raster;
mod wire;

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};

pub use camera::View;
use draw::Mesh;
use math::{Box3, V3, linear_to_srgb, v3};

/// What the labels name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Labels {
    /// Each top-level part by its ref.
    Parts,
    /// Each wire end by the hole or header pin it goes into, as the scene names it.
    Holes,
    /// Each wire end by the pins it reaches, through a breadboard's strips.
    Pins,
    None,
}

/// How a printed part, such as a case, draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pieces {
    /// See-through, as the viewer draws it first.
    See,
    Solid,
    Hide,
    /// Solid, cut level halfway up, so what it holds shows.
    Cut,
}

pub struct Options {
    pub view: View,
    /// A ref, such as `@led1`, to frame alone.
    pub focus: Option<String>,
    pub labels: Labels,
    pub pieces: Pieces,
    pub width: usize,
    pub height: usize,
    /// A catalog card: a clear background with no floor, framed tight on the 3D view.
    pub card: bool,
    pub threads: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            view: View::Iso,
            focus: None,
            labels: Labels::Parts,
            pieces: Pieces::See,
            width: 1280,
            height: 960,
            card: false,
            threads: 1,
        }
    }
}

/// What to draw: the session's messages, each part model's bytes by its URL in `scene`, and
/// for [`Labels::Pins`] the pins each wire end reaches, by the end's name.
pub struct Input<'a> {
    pub scene: &'a Value,
    pub frame: &'a Value,
    pub models: &'a BTreeMap<String, Arc<[u8]>>,
    pub pins: &'a BTreeMap<String, Vec<String>>,
}

pub struct Picture {
    pub png: Vec<u8>,
    pub width: usize,
    pub height: usize,
    /// Where the camera stood, for `--json`.
    pub camera: Value,
    /// What did not draw as the scene says, one line each.
    pub notes: Vec<String>,
}

/// The largest picture side, so a typo cannot ask for gigabytes.
pub const MAX_SIDE: usize = 2048;

pub fn render(input: &Input, options: &Options) -> Result<Picture, String> {
    let (width, height) = (options.width, options.height);
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!(
            "a picture is 1 to {MAX_SIDE} pixels a side, not {width}x{height}"
        ));
    }
    let models: BTreeMap<String, Result<model::Model, String>> = input
        .models
        .iter()
        .map(|(url, bytes)| (url.clone(), model::read(bytes)))
        .collect();
    let mut drawn = draw::draw(input.scene, input.frame, &models);
    let focus = match &options.focus {
        None => None,
        Some(want) => {
            let want = format!("@{}", want.trim_start_matches('@'));
            let found = drawn
                .parts
                .iter()
                .find(|(r, _)| *r == want)
                .map(|(_, b)| *b);
            match found {
                Some(b) if !b.is_empty() => Some(b),
                Some(_) => return Err(format!("{want} draws nothing to frame")),
                None => {
                    let known: Vec<&str> = drawn.tops.iter().map(|(r, _)| r.as_str()).collect();
                    return Err(format!(
                        "no part {want} in the scene; its parts are {}",
                        known.join(", ")
                    ));
                }
            }
        }
    };
    pieces(&mut drawn.meshes, options.pieces);
    let cam = if options.card {
        camera::card(&drawn.meshes, width, height)
    } else {
        let boxes = focus.map_or_else(|| drawn.framed.clone(), |b| vec![b]);
        camera::frame(options.view, &boxes, width, height)
    };
    let settings = raster::Settings {
        width,
        height,
        ss: 2,
        threads: options.threads.max(1),
        stage: (!options.card).then(raster::Stage::dark),
    };
    let mut rgba = raster::render(&drawn, &cam, &settings);
    let labels = labels(&drawn, input.pins, options.labels, &cam, width, height);
    label::draw(&mut rgba, width, height, &labels);
    Ok(Picture {
        png: png::encode(width, height, &rgba),
        width,
        height,
        camera: {
            let mut described = camera::describe(&cam);
            described["view"] = json!(if options.card {
                "card"
            } else {
                options.view.name()
            });
            described
        },
        notes: drawn.errors,
    })
}

/// The printed parts' meshes as `mode` draws them.
fn pieces(meshes: &mut Vec<Mesh>, mode: Pieces) {
    match mode {
        Pieces::See => {}
        Pieces::Hide => meshes.retain(|m| !m.printed),
        Pieces::Solid | Pieces::Cut => {
            let mut held = Box3::EMPTY;
            for mesh in meshes.iter_mut().filter(|m| m.printed) {
                mesh.mat.opacity = 1.0;
                for p in &mesh.pos {
                    held.add(V3::of(*p));
                }
            }
            if mode == Pieces::Cut && !held.is_empty() {
                let level = (held.min.y + held.max.y) / 2.0;
                for mesh in meshes.iter_mut().filter(|m| m.printed) {
                    cut(mesh, level as f32);
                    // The inside shows through the cut and draws as its cut face.
                    mesh.mat.double_sided = true;
                }
            }
        }
    }
}

/// Keeps the part of `mesh` at or below height `level`, each triangle cut at the plane.
fn cut(mesh: &mut Mesh, level: f32) {
    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut idx = Vec::new();
    for t in mesh.idx.as_chunks::<3>().0 {
        let corners: Vec<([f32; 3], [f32; 3])> = t
            .iter()
            .map(|&i| (mesh.pos[i as usize], mesh.nrm[i as usize]))
            .collect();
        let mut poly = Vec::new();
        for k in 0..3 {
            let (a, na) = corners[k];
            let (b, nb) = corners[(k + 1) % 3];
            let (da, db) = (level - a[1], level - b[1]);
            if da >= 0.0 {
                poly.push((a, na));
            }
            if (da >= 0.0) != (db >= 0.0) {
                let s = da / (da - db);
                poly.push((
                    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * s),
                    std::array::from_fn(|i| na[i] + (nb[i] - na[i]) * s),
                ));
            }
        }
        if poly.len() < 3 {
            continue;
        }
        let base = pos.len() as u32;
        for (p, n) in &poly {
            pos.push(*p);
            nrm.push(*n);
        }
        for k in 1..poly.len() as u32 - 1 {
            idx.extend_from_slice(&[base, base + k, base + k + 1]);
        }
    }
    mesh.pos = pos;
    mesh.nrm = nrm;
    mesh.idx = idx;
    mesh.uv.clear();
}

fn labels(
    drawn: &draw::Drawn,
    pins: &BTreeMap<String, Vec<String>>,
    which: Labels,
    cam: &raster::Camera,
    width: usize,
    height: usize,
) -> Vec<label::Label> {
    let shown = |name: &str| name.trim_start_matches('@').to_string();
    let swatch = |c: [f32; 3]| {
        Some(c.map(|v| libm::roundf(linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0) as u8))
    };
    let mut out = Vec::new();
    match which {
        Labels::None => {}
        Labels::Parts => {
            for (r, b) in &drawn.tops {
                if b.is_empty() {
                    continue;
                }
                let top = v3(
                    (b.min.x + b.max.x) / 2.0,
                    b.max.y,
                    (b.min.z + b.max.z) / 2.0,
                );
                if let Some(at) = cam.project(top, width, height) {
                    out.push(label::Label {
                        at,
                        text: shown(r),
                        swatch: None,
                    });
                }
            }
        }
        Labels::Holes | Labels::Pins => {
            for (at, name, colour) in &drawn.ends {
                let text = if which == Labels::Pins {
                    match pins.get(name.trim_start_matches('@')) {
                        Some(reached) if !reached.is_empty() => reached
                            .iter()
                            .map(|p| shown(p))
                            .collect::<Vec<_>>()
                            .join(" "),
                        _ => shown(name),
                    }
                } else {
                    shown(name)
                };
                if let Some(px) = cam.project(*at, width, height) {
                    out.push(label::Label {
                        at: px,
                        text,
                        swatch: swatch(*colour),
                    });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_keeps_what_lies_below_the_level() {
        let mut mesh = Mesh {
            pos: vec![[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [2.0, 0.0, 0.0]],
            nrm: vec![[0.0, 0.0, 1.0]; 3],
            uv: Vec::new(),
            idx: vec![0, 1, 2],
            mat: draw::Material::plastic([0.5; 3], 0.5),
            printed: true,
        };
        cut(&mut mesh, 1.0);
        assert!(mesh.pos.iter().all(|p| p[1] <= 1.0));
        assert_eq!(mesh.idx.len(), 6);
    }
}
