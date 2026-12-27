//! Draws a picture of a scene as the viewer shows it: the session's `scene` and `frame`
//! messages and the parts' models in, a PNG out. It runs on the CPU in plain Rust, so `orbe
//! render`, the build sheet and the catalog's card pictures need no browser and no GPU, and the
//! same scene gives the same bytes on every machine.
//!
//! Only `orbe` itself uses this crate. The page in a browser draws with three.js, so the
//! renderer stays out of the WASM the site loads.

// Pixel and colour arithmetic reads best indexed by channel.
#![allow(clippy::needless_range_loop)]

pub mod aim;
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
                    let known: Vec<&str> = drawn.top_names.iter().map(String::as_str).collect();
                    return Err(format!(
                        "no part {want} in the scene; its parts are {}",
                        known.join(", ")
                    ));
                }
            }
        }
    };
    let (png, cam) = paint(&mut drawn, focus, input.pins, options);
    Ok(Picture {
        png,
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

/// The PNG of `drawn` as `options` asks, and where the camera stood.
fn paint(
    drawn: &mut draw::Drawn,
    focus: Option<Box3>,
    pins: &BTreeMap<String, Vec<String>>,
    options: &Options,
) -> (Vec<u8>, raster::Camera) {
    let (width, height) = (options.width, options.height);
    let (cam, labels) = place(drawn, focus, pins, options);
    let settings = raster::Settings {
        width,
        height,
        ss: 2,
        threads: options.threads.max(1),
        stage: (!options.card).then_some(raster::Stage::Grid),
    };
    let mut rgba = raster::render(drawn, &cam, &settings);
    label::draw(&mut rgba, width, height, &labels);
    (png::encode(width, height, &rgba), cam)
}

/// Draws the printed parts as `options` asks, then frames the camera on what draws, or on
/// `focus`, and places the labels it sees.
fn place(
    drawn: &mut draw::Drawn,
    focus: Option<Box3>,
    pins: &BTreeMap<String, Vec<String>>,
    options: &Options,
) -> (raster::Camera, Vec<label::Label>) {
    let (width, height) = (options.width, options.height);
    pieces(&mut drawn.meshes, options.pieces);
    let cam = if options.card {
        camera::card(&drawn.meshes, width, height)
    } else {
        let boxes = focus.map_or_else(|| drawn.framed(), |b| vec![b]);
        camera::frame(options.view, &boxes, width, height)
    };
    let labels = labels(drawn, pins, options.labels, &cam, width, height);
    let labels = if matches!(options.pieces, Pieces::Solid | Pieces::Cut) {
        unhidden(drawn, &cam, labels)
    } else {
        labels.into_iter().map(|(label, _, _)| label).collect()
    };
    (cam, labels)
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
                    if let Some(of) = &mut mesh.of {
                        for b in [&mut of.rest, &mut of.posed] {
                            *b = below(*b, level);
                        }
                    }
                }
            }
        }
    }
}

/// The part of `b` at or below height `level`.
fn below(b: Box3, level: f64) -> Box3 {
    if b.is_empty() || b.min.y > level {
        return Box3::EMPTY;
    }
    let mut out = b;
    out.max.y = out.max.y.min(level);
    out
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

/// A label, the point it names, and the top-level part it names, if it names one.
type Placed = (label::Label, V3, Option<usize>);

/// The labels whose point the camera sees past every solid printed part, such as a closed
/// case, but the part a label names.
fn unhidden(drawn: &draw::Drawn, cam: &raster::Camera, labels: Vec<Placed>) -> Vec<label::Label> {
    let solid: Vec<&Mesh> = drawn
        .meshes
        .iter()
        .filter(|m| m.printed && m.mat.opacity >= 1.0)
        .collect();
    labels
        .into_iter()
        .filter(|(_, at, top)| {
            !solid.iter().any(|mesh| {
                let own = top.is_some() && mesh.of.and_then(|of| of.top) == *top;
                !own && hides(mesh, cam, *at)
            })
        })
        .map(|(label, _, _)| label)
        .collect()
}

/// Whether a triangle of `mesh` lies between the camera and `at`, more than a hair before it.
fn hides(mesh: &Mesh, cam: &raster::Camera, at: V3) -> bool {
    // In the camera's frame, which looks down -z: a perspective camera sees `at` from its
    // eye, and an orthographic one straight along -z.
    let q = cam.view.point(at);
    let (from, dir) = match cam.proj {
        raster::Proj::Persp { .. } => (v3(0.0, 0.0, 0.0), q),
        raster::Proj::Ortho { .. } => (v3(q.x, q.y, 0.0), v3(0.0, 0.0, q.z)),
    };
    let length = libm::sqrt(dir.dot(dir));
    if length <= HAIR {
        return false;
    }
    let before = 1.0 - HAIR / length;
    let corner = |i: u32| cam.view.point(V3::of(mesh.pos[i as usize]));
    mesh.idx.as_chunks::<3>().0.iter().any(|t| {
        let [a, b, c] = [corner(t[0]), corner(t[1]), corner(t[2])];
        // Moller and Trumbore's ray and triangle test.
        let (e1, e2) = (b - a, c - a);
        let p = dir.cross(e2);
        let det = e1.dot(p);
        if det.abs() < 1e-12 {
            return false;
        }
        let s = from - a;
        let u = s.dot(p) / det;
        if !(0.0..=1.0).contains(&u) {
            return false;
        }
        let qv = s.cross(e1);
        let v = dir.dot(qv) / det;
        if v < 0.0 || u + v > 1.0 {
            return false;
        }
        let t = e2.dot(qv) / det;
        t > 0.0 && t < before
    })
}

/// How far before a label's point, in mm, a surface may sit and still not hide it, so a label
/// on a part's own top shows.
const HAIR: f64 = 0.5;

fn labels(
    drawn: &draw::Drawn,
    pins: &BTreeMap<String, Vec<String>>,
    which: Labels,
    cam: &raster::Camera,
    width: usize,
    height: usize,
) -> Vec<Placed> {
    let shown = |name: &str| name.trim_start_matches('@').to_string();
    let swatch = |c: [f32; 3]| {
        Some(c.map(|v| libm::roundf(linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0) as u8))
    };
    let mut out = Vec::new();
    match which {
        Labels::None => {}
        Labels::Parts => {
            for (top, (r, b)) in drawn.tops().iter().enumerate() {
                if b.is_empty() {
                    continue;
                }
                let anchor = v3(
                    (b.min.x + b.max.x) / 2.0,
                    b.max.y,
                    (b.min.z + b.max.z) / 2.0,
                );
                if let Some(at) = cam.project(anchor, width, height) {
                    out.push((
                        label::Label {
                            at,
                            text: shown(r),
                            swatch: None,
                        },
                        anchor,
                        Some(top),
                    ));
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
                    out.push((
                        label::Label {
                            at: px,
                            text,
                            swatch: swatch(*colour),
                        },
                        *at,
                        None,
                    ));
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
            of: None,
            wire: None,
            casts: true,
        };
        cut(&mut mesh, 1.0);
        assert!(mesh.pos.iter().all(|p| p[1] <= 1.0));
        assert_eq!(mesh.idx.len(), 6);
    }

    /// A closed box from `min` to `max`, whose triangles face out, as the part `top` draws it.
    fn cube(min: V3, max: V3, top: usize, printed: bool) -> Mesh {
        let (mut pos, mut nrm, mut idx) = (Vec::new(), Vec::new(), Vec::new());
        let corner = |k: usize| {
            v3(
                if k & 1 == 0 { min.x } else { max.x },
                if k & 2 == 0 { min.y } else { max.y },
                if k & 4 == 0 { min.z } else { max.z },
            )
        };
        // Each face's four corners, counter-clockwise seen from outside.
        for (face, n) in [
            ([0, 4, 6, 2], [-1.0, 0.0, 0.0]),
            ([1, 3, 7, 5], [1.0, 0.0, 0.0]),
            ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
            ([2, 6, 7, 3], [0.0, 1.0, 0.0]),
            ([0, 2, 3, 1], [0.0, 0.0, -1.0]),
            ([4, 5, 7, 6], [0.0, 0.0, 1.0]),
        ] {
            let base = pos.len() as u32;
            for k in face {
                pos.push(corner(k).f32());
                nrm.push(n);
            }
            idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        let mut b = Box3::EMPTY;
        b.add(min);
        b.add(max);
        Mesh {
            pos,
            nrm,
            uv: Vec::new(),
            idx,
            mat: draw::Material::plastic([0.5; 3], 0.5),
            printed,
            of: Some(draw::Of {
                rest: b,
                posed: b,
                top: Some(top),
                cable: false,
            }),
            wire: None,
            casts: true,
        }
    }

    /// A board 50 by 2 by 30 mm, and a closed printed case 100 by 40 by 80 mm around it.
    fn boxed() -> draw::Drawn {
        let mut case = cube(v3(-50.0, 0.0, -40.0), v3(50.0, 40.0, 40.0), 1, true);
        case.mat.opacity = 0.3;
        draw::Drawn {
            milky: Vec::new(),
            meshes: vec![
                cube(v3(-25.0, 5.0, -15.0), v3(25.0, 7.0, 15.0), 0, false),
                case,
            ],
            boxes: Vec::new(),
            wire_boxes: Vec::new(),
            parts: Vec::new(),
            top_names: vec!["@board".into(), "@case".into()],
            ends: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn placed(pieces: Pieces) -> (draw::Drawn, raster::Camera, Vec<String>) {
        let mut drawn = boxed();
        let options = Options {
            pieces,
            width: 400,
            height: 300,
            ..Options::default()
        };
        let (cam, labels) = place(&mut drawn, None, &BTreeMap::new(), &options);
        let texts = labels.into_iter().map(|l| l.text).collect();
        (drawn, cam, texts)
    }

    #[test]
    fn a_see_through_case_shows_the_label_of_each_part() {
        let (_, _, labels) = placed(Pieces::See);
        assert_eq!(labels, ["board", "case"]);
    }

    #[test]
    fn a_solid_case_hides_the_labels_of_the_parts_inside_it() {
        let (_, _, labels) = placed(Pieces::Solid);
        assert_eq!(labels, ["case"]);
    }

    #[test]
    fn a_hidden_case_has_no_label_and_the_camera_frames_what_is_left() {
        let (drawn, cam, labels) = placed(Pieces::Hide);
        assert_eq!(labels, ["board"]);
        let framed = drawn.framed();
        assert_eq!(framed.len(), 1);
        assert_eq!(framed[0].max.x, 25.0);
        // The board fills the frame as it would alone.
        let mut alone = boxed();
        alone.meshes.truncate(1);
        let want = camera::frame(View::Iso, &alone.framed(), 400, 300);
        assert_eq!(cam.eye.x, want.eye.x);
        assert_eq!(cam.eye.z, want.eye.z);
    }

    #[test]
    fn a_usb_cable_may_run_out_of_the_picture() {
        let mut drawn = boxed();
        let whole = drawn.framed_whole();
        for of in drawn.meshes[1..].iter_mut().filter_map(|m| m.of.as_mut()) {
            of.cable = true;
        }
        assert_eq!(drawn.framed().len(), 1);
        assert_eq!(drawn.framed_whole().len(), whole.len());
    }

    #[test]
    fn a_cut_case_labels_and_frames_at_its_cut() {
        let (drawn, _, labels) = placed(Pieces::Cut);
        // The cut opens the case, so the board inside is seen and keeps its label.
        assert_eq!(labels, ["board", "case"]);
        let tops = drawn.tops();
        assert_eq!(tops[1].1.max.y, 20.0);
        assert!(drawn.framed().iter().all(|b| b.max.y <= 20.0));
    }

    /// A small scene that reaches each step of a picture: a lit LED that blooms, a pixel that
    /// glows its own colour, a screen, a metal part, a see-through printed case, a wire with
    /// its housings, the floor, shadows and the labels' glyphs.
    fn still_life() -> draw::Drawn {
        let mut drawn = boxed();
        let mut board = cube(v3(-25.0, 5.0, -15.0), v3(25.0, 7.0, 15.0), 0, false);
        board.mat = draw::Material::plastic([0.02, 0.2, 0.05], 0.6);
        let mut led = cube(v3(-15.0, 7.0, -4.0), v3(-9.0, 14.0, 2.0), 0, false);
        led.mat.base = [1.0, 0.1, 0.05];
        led.mat.emissive = [3.0, 0.3, 0.1];
        led.mat.bloom = draw::Bloom::Threshold;
        let mut pixel = cube(v3(-5.0, 7.0, -4.0), v3(0.0, 10.0, 1.0), 0, false);
        pixel.mat.emissive = [0.1, 0.4, 1.0];
        pixel.mat.bloom = draw::Bloom::Pixel([0.1, 0.4, 1.0]);
        let mut metal = cube(v3(5.0, 7.0, 5.0), v3(20.0, 9.0, 12.0), 0, false);
        metal.mat.metallic = 1.0;
        metal.mat.roughness = 0.3;
        metal.mat.base = [0.8, 0.8, 0.85];
        let mut screen = cube(v3(5.0, 7.0, -12.0), v3(20.0, 8.0, 0.0), 0, false);
        let lo = screen
            .pos
            .iter()
            .fold([f32::MAX; 2], |m, p| [m[0].min(p[0]), m[1].min(p[2])]);
        screen.uv = screen
            .pos
            .iter()
            .map(|p| [(p[0] - lo[0]) / 15.0, (p[2] - lo[1]) / 12.0])
            .collect();
        let image = draw::Image {
            w: 2,
            h: 2,
            px: vec![
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 1.0, 1.0],
            ],
        };
        screen.mat.screen = Some((Arc::new(image), 1.0));
        let points = [
            v3(-20.0, 9.0, 10.0),
            v3(-10.0, 30.0, 25.0),
            v3(10.0, 12.0, 30.0),
        ];
        let wire = draw::Material::plastic([0.4, 0.05, 0.6], 0.38);
        let housing = draw::Material::plastic([0.01; 3], 0.55);
        drawn.meshes[0] = board;
        let mut case = cube(v3(28.0, 0.0, -15.0), v3(48.0, 20.0, 15.0), 1, true);
        case.mat.opacity = 0.3;
        drawn.meshes[1] = case;
        drawn.meshes.extend([
            led,
            pixel,
            metal,
            screen,
            wire::tube(&points, wire),
            wire::housing(points[0], v3(0.0, -1.0, 0.0), housing.clone()),
            wire::housing(points[2], v3(0.0, -1.0, 0.0), housing),
        ]);
        let mut all = Box3::EMPTY;
        for b in drawn.framed() {
            all.union(&b);
        }
        drawn.boxes = vec![all];
        drawn.wire_boxes = vec![{
            let mut b = Box3::EMPTY;
            points.iter().for_each(|p| b.add(*p));
            b
        }];
        drawn
    }

    /// The picture of [`still_life`] is the same bytes on every target. `ORBE_BLESS=1` writes
    /// it again. `packages/render/scripts/wasi-check.sh` runs this test on wasm32 too, so a
    /// pass there and here means both targets draw the same bytes.
    #[test]
    fn the_still_life_is_the_same_bytes_on_every_target() {
        let options = Options {
            width: 240,
            height: 180,
            threads: 1,
            ..Options::default()
        };
        let (png, _) = paint(&mut still_life(), None, &BTreeMap::new(), &options);
        let golden = include_bytes!("../tests/golden/still-life.png");
        if std::env::var_os("ORBE_BLESS").is_some() {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/still-life.png");
            std::fs::write(path, &png).unwrap();
            return;
        }
        assert!(
            png == golden,
            "the still life differs from tests/golden/still-life.png"
        );
    }
}
