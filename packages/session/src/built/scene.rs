//! A port of the parts of `packages/viewer/src/build.ts`, `wire-geometry.ts`, `wire-mesh.tsx`,
//! `layout.ts`, `glow.ts` and `screen.ts` a still picture needs. Output is in the viewer's world:
//! mm, +Y up, part (x, y, z) at world (x, z, -y).

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use super::glb::{self, Glb};
use super::math::{M4, V3, hex_linear, luminance, quat_from_units, srgb_to_linear, v3};

#[derive(Clone)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    /// Linear RGB and alpha, rows top to bottom.
    pub px: Vec<[f32; 4]>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Bloom {
    None,
    /// An LED lit by its current at or above its full current: bloom by the frame's luminance.
    Threshold,
    /// An addressable LED: its own light, glow colour times duty.
    Pixel([f32; 3]),
}

#[derive(Clone)]
pub struct Material {
    pub base: [f32; 3],
    pub metallic: f32,
    pub roughness: f32,
    /// The room image's strength on this finish.
    pub env: f32,
    pub emissive: [f32; 3],
    pub bloom: Bloom,
    /// A screen's glass and how much of its light it gives.
    pub screen: Option<(Arc<Image>, f32)>,
    pub opacity: f32,
    pub double_sided: bool,
    /// A printed part checked by its mesh, such as a case.
    pub printed: bool,
}

impl Material {
    pub fn plastic(base: [f32; 3], roughness: f32) -> Material {
        Material {
            base,
            metallic: 0.0,
            roughness,
            env: PLASTIC_ROOM,
            emissive: [0.0; 3],
            bloom: Bloom::None,
            screen: None,
            opacity: 1.0,
            double_sided: false,
            printed: false,
        }
    }
}

pub struct Mesh {
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub idx: Vec<u32>,
    pub mat: Material,
}

#[derive(Clone, Copy, Debug)]
pub struct Box3 {
    pub min: V3,
    pub max: V3,
}

impl Box3 {
    pub fn empty() -> Box3 {
        Box3 { min: v3(f64::INFINITY, f64::INFINITY, f64::INFINITY), max: v3(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY) }
    }
    pub fn add(&mut self, p: V3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }
    pub fn union(&mut self, b: &Box3) {
        self.min = self.min.min(b.min);
        self.max = self.max.max(b.max);
    }
    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x
    }
    pub fn centre(&self) -> V3 {
        (self.min + self.max) * 0.5
    }
}

pub fn union(boxes: &[Box3]) -> Box3 {
    if boxes.is_empty() {
        return Box3 { min: V3::default(), max: V3::default() };
    }
    let mut b = Box3::empty();
    for x in boxes {
        b.union(x);
    }
    b
}

pub struct WireEndLabel {
    pub at: V3,
    pub text: String,
    pub colour: [f32; 3],
}

pub struct Built {
    pub meshes: Vec<Mesh>,
    /// One box per top-level instance and per wire, as `BuiltScene.boxes`.
    pub boxes: Vec<Box3>,
    /// One box per drawn mesh, plus one per wire, as `drawnBoxes`, for framing.
    pub drawn: Vec<Box3>,
    pub errors: Vec<String>,
    /// Each top-level instance's ref and box.
    pub tops: Vec<(String, Box3)>,
    pub wire_ends: Vec<WireEndLabel>,
    /// Each part's ref with the box of its own body, at any depth, for `--focus`.
    pub parts: Vec<(String, Box3)>,
}

pub const METAL_ROOM: f32 = 0.42;
pub const PLASTIC_ROOM: f32 = 0.18;
const UNLIT: f32 = 0.3;
pub const SEE_THROUGH_OPACITY: f32 = 0.3;

/// Part frame into the viewer's world.
pub fn to_three() -> M4 {
    M4([[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]])
}

fn vec3(v: &Value) -> V3 {
    let f = |i: usize| v.get(i).and_then(Value::as_f64).unwrap_or(0.0);
    v3(f(0), f(1), f(2))
}

fn placement(p: &Value) -> M4 {
    M4::placement(vec3(&p["at"]), vec3(&p["rotate"]))
}

/// One mesh before its top-level instance is placed: transform relative to the top group.
struct Pending<'a> {
    prim: &'a glb::Prim,
    rel: M4,
    /// `rel` before joints pose it, which framing uses, as the viewer frames the built scene.
    rest: M4,
    mat: Material,
    uv: Vec<[f32; 2]>,
    /// The instance path joined by dots, whose body this mesh is.
    owner: String,
}

struct Builder<'a> {
    scene: &'a Value,
    frame: &'a Value,
    models: &'a HashMap<String, Result<Glb, String>>,
    /// Path joined by dots, to its top-level index and transform relative to the top group.
    groups: HashMap<String, (usize, M4)>,
    pending: Vec<Vec<Pending<'a>>>,
    see_through: Vec<bool>,
    errors: Vec<String>,
}

fn ref_of(path: &[String]) -> String {
    format!("@{}", path.join("."))
}

fn param_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(0.0);
            if f.fract() == 0.0 && f.abs() < 1e15 { format!("{}", f as i64) } else { format!("{f}") }
        }
        other => other.to_string(),
    }
}

const DIGIT: [&str; 10] = ["#161616", "#6b3a1f", "#d12b2b", "#ff8a1e", "#f2d21b", "#2f9e44", "#2f5fd0", "#7b3ff0", "#8d8d8d", "#f4f4f4"];

fn four_bands(ohms: f64) -> Option<[&'static str; 4]> {
    if !(ohms > 0.0 && ohms.is_finite()) {
        return None;
    }
    let mut exponent = libm::floor(libm::log10(ohms)) as i32 - 1;
    let mut digits = libm::round(ohms / libm::pow(10.0, exponent as f64));
    if digits >= 100.0 {
        exponent += 1;
        digits = libm::round(digits / 10.0);
    } else if digits < 10.0 {
        exponent -= 1;
        digits = libm::round(ohms / libm::pow(10.0, exponent as f64));
    }
    let band3 = match exponent {
        -2 => "#c0c0c0",
        -1 => "#d4af37",
        e if (0..10).contains(&e) => DIGIT[e as usize],
        _ => return None,
    };
    let d = digits as usize;
    Some([DIGIT.get(d / 10)?, DIGIT[d % 10], band3, "#d4af37"])
}

fn decode_base64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

fn glow_colour(base: [f32; 3]) -> [f32; 3] {
    let l = luminance(base);
    if l > 0.0 { [base[0] / l, base[1] / l, base[2] / l] } else { [1.0; 3] }
}

impl<'a> Builder<'a> {
    fn part(&self, id: &str) -> &'a Value {
        &self.scene["parts"][id]
    }

    fn channel(&self, kind: &str, name: &str) -> Option<usize> {
        self.scene["channels"][kind].as_array()?.iter().position(|v| v.as_str() == Some(name))
    }

    fn draw_body(&mut self, top: usize, inst: &'a Value, path: &[String], rel: M4) -> Result<(), String> {
        let part_id = inst["part"].as_str().unwrap_or("");
        let part = self.part(part_id);
        let Some(url) = part["model"].as_str() else { return Ok(()) };
        let glb = match self.models.get(url) {
            Some(Ok(g)) => g,
            Some(Err(e)) => return Err(e.clone()),
            None => return Err(format!("model {url} is not loaded")),
        };
        let r = ref_of(path);
        let owner = path.join(".");
        let view = &part["view"];
        let params = &inst["params"];
        // Press: the joint's node slides while the switch is closed.
        let mut press: Option<(String, V3)> = None;
        if let Some(joint) = part["controls"]["press"]["joint"].as_str() {
            if let Some(ch) = self.channel("switches", &r) {
                let j = &part["joints"][joint];
                let closed = self.frame["switches"].get(ch).and_then(Value::as_f64).unwrap_or(0.0) > 0.5;
                if closed {
                    let range = j["range"].as_f64().unwrap_or(0.0);
                    press = Some((j["node"].as_str().unwrap_or("").to_string(), vec3(&j["slide"]) * range));
                }
            }
        }
        let fit = part["fit"].as_str() == Some("mesh");
        // Turn joints posed by a param: the frame's live value, else the instance's own.
        let mut turns: Vec<(String, M4)> = Vec::new();
        for (_, j) in part["joints"].as_object().into_iter().flatten() {
            let (Some(node), Some(by)) = (j["node"].as_str(), j.get("by").filter(|b| !b.is_null())) else { continue };
            if j["turn"].is_null() || node.contains('/') {
                continue;
            }
            let param = by["param"].as_str().unwrap_or("");
            let live = self.scene["params"].as_array().and_then(|ps| ps.iter().position(|p| p["ref"].as_str() == Some(&format!("{r}.{param}"))));
            let (min, max) = (by["min"].as_f64().unwrap_or(0.0), by["max"].as_f64().unwrap_or(1.0));
            let continuous = j["continuous"].as_bool().unwrap_or(false);
            let value = live
                .and_then(|ch| self.frame["params"].get(ch).and_then(Value::as_f64))
                .or_else(|| params[param].as_f64())
                .unwrap_or(if continuous { 0.0 } else { (min + max) / 2.0 });
            let range = j["range"].as_f64().unwrap_or(0.0).to_radians();
            let angle = if continuous { value * range } else { ((value - min) / (max - min) - 0.5) * range };
            let Some(nm) = glb::node_matrix(glb, node) else { continue };
            let o = nm.point(V3::default());
            let axis = vec3(&j["turn"]).norm();
            let (sn, cs) = (libm::sin(angle), libm::cos(angle));
            let (x, y, z) = (axis.x, axis.y, axis.z);
            let t = 1.0 - cs;
            let rot = M4([
                [t * x * x + cs, t * x * y - sn * z, t * x * z + sn * y, 0.0],
                [t * x * y + sn * z, t * y * y + cs, t * y * z - sn * x, 0.0],
                [t * x * z - sn * y, t * y * z + sn * x, t * z * z + cs, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]);
            turns.push((node.to_string(), M4::translate(o).mul(&rot).mul(&M4::translate(-o))));
        }
        for placed in glb::walk(glb) {
            let has = |node: &str| placed.names.iter().any(|n| *n == node);
            let gm = placed.prim.material.and_then(|m| glb.materials.get(m)).cloned().unwrap_or(glb::GlbMaterial {
                base: [1.0; 4],
                metallic: 1.0,
                roughness: 1.0,
                double_sided: false,
                blend: false,
            });
            let mut mat = Material {
                base: [gm.base[0], gm.base[1], gm.base[2]],
                metallic: gm.metallic,
                roughness: gm.roughness,
                env: if gm.metallic >= 0.5 { METAL_ROOM } else { PLASTIC_ROOM },
                emissive: [0.0; 3],
                bloom: Bloom::None,
                screen: None,
                opacity: if gm.blend { gm.base[3] } else { 1.0 },
                double_sided: gm.double_sided,
                printed: false,
            };
            let mut uv = Vec::new();
            for t in view["tint"].as_array().into_iter().flatten() {
                let (node, by) = (t["node"].as_str().unwrap_or(""), t["by"].as_str().unwrap_or(""));
                if !has(node) {
                    continue;
                }
                if let Some(tint) = part["tints"][by][param_string(&params[by])].as_str() {
                    mat.base = hex_linear(tint);
                }
            }
            for rc in view["recolour"].as_array().into_iter().flatten() {
                let by = rc["by"].as_str().unwrap_or("");
                let Some(bands) = params[by].as_f64().and_then(four_bands) else { continue };
                for (i, node) in rc["nodes"].as_array().into_iter().flatten().enumerate() {
                    if node.as_str().is_some_and(&has) {
                        mat.base = hex_linear(bands[i.min(3)]);
                    }
                }
            }
            for g in view["glow"].as_array().into_iter().flatten() {
                let (node, by) = (g["node"].as_str().unwrap_or(""), g["by"].as_str().unwrap_or(""));
                if !has(node) {
                    continue;
                }
                let full = part["readings"]["brightness"]["full"].as_f64();
                let current = |ch: usize| self.frame["led_a"].get(ch).and_then(Value::as_f64).unwrap_or(0.0);
                let drive = if by == "brightness" {
                    self.channel("leds", &r).zip(full).map(|(ch, full)| (current(ch) / full, None))
                } else if let Some((ch, full)) = self.channel("leds", &format!("{r}.{by}")).zip(full) {
                    Some((current(ch) / full, None))
                } else {
                    self.channel("pixels", &r).map(|ch| {
                        let rgb = &self.frame["pixel_rgb"][ch];
                        let c = |i: usize| rgb.get(i).and_then(Value::as_f64).unwrap_or(0.0);
                        let (rr, gg, bb) = (c(0), c(1), c(2));
                        let peak = rr.max(gg).max(bb);
                        if peak > 0.0 {
                            let colour = [
                                srgb_to_linear((rr / peak) as f32),
                                srgb_to_linear((gg / peak) as f32),
                                srgb_to_linear((bb / peak) as f32),
                            ];
                            let lin = peak / 255.0;
                            let intensity = if peak >= 255.0 {
                                1.0
                            } else if lin < 0.0031308 {
                                lin * 12.92
                            } else {
                                1.055 * libm::pow(lin, 1.0 / 2.4) - 0.055
                            };
                            (intensity, Some((colour, lin as f32)))
                        } else {
                            (0.0, Some(([0.0; 3], 0.0)))
                        }
                    })
                };
                let Some((intensity, pixel)) = drive else { continue };
                let intensity = if intensity.is_finite() && intensity > 0.0 { intensity as f32 } else { 0.0 };
                let base = mat.base;
                let glow = match pixel {
                    Some((colour, _)) => colour,
                    None => glow_colour(base),
                };
                mat.emissive = [glow[0] * intensity, glow[1] * intensity, glow[2] * intensity];
                let k = UNLIT * (1.0 - intensity).max(0.0);
                mat.base = [base[0] * k, base[1] * k, base[2] * k];
                mat.bloom = match pixel {
                    Some((colour, duty)) if intensity > 0.0 => Bloom::Pixel([colour[0] * duty, colour[1] * duty, colour[2] * duty]),
                    Some(_) => Bloom::None,
                    None if intensity >= 1.0 => Bloom::Threshold,
                    None => Bloom::None,
                };
            }
            for s in view["screen"].as_array().into_iter().flatten() {
                let node = s["node"].as_str().unwrap_or("");
                if !has(node) {
                    continue;
                }
                let Some(ch) = self.channel("screens", &r) else { continue };
                let (lo, hi) = glb::bounds(&placed.prim.pos);
                let w = (hi.x - lo.x).max(f64::EPSILON);
                let d = (hi.y - lo.y).max(f64::EPSILON);
                uv = placed.prim.pos.iter().map(|p| [((p[0] as f64 - lo.x) / w) as f32, ((hi.y - p[1] as f64) / d) as f32]).collect();
                mat.base = [0.0; 3];
                let glass = &self.frame["screens"][ch];
                let light = self.frame["screen_light"].get(ch).and_then(Value::as_f64).unwrap_or(1.0).clamp(0.0, 1.0) as f32;
                if let (Some(width), Some(height), Some(rgba)) = (glass["width"].as_u64(), glass["height"].as_u64(), glass["rgba"].as_str()) {
                    let bytes = decode_base64(rgba);
                    let (w, h) = (width as usize, height as usize);
                    if bytes.len() == w * h * 4 {
                        let px = bytes
                            .chunks(4)
                            .map(|c| {
                                [
                                    srgb_to_linear(c[0] as f32 / 255.0),
                                    srgb_to_linear(c[1] as f32 / 255.0),
                                    srgb_to_linear(c[2] as f32 / 255.0),
                                    c[3] as f32 / 255.0,
                                ]
                            })
                            .collect();
                        mat.screen = Some((Arc::new(Image { w, h, px }), light));
                    }
                }
            }
            if fit {
                mat.metallic = 0.0;
                mat.env = PLASTIC_ROOM;
                mat.opacity = SEE_THROUGH_OPACITY;
                mat.printed = true;
                mat.double_sided = true;
            }
            let mut m = rel;
            for (node, turn) in &turns {
                if has(node) {
                    m = m.mul(turn);
                }
            }
            if let Some((node, delta)) = &press {
                if has(node) {
                    m = m.mul(&M4::translate(*delta));
                }
            }
            m = m.mul(&placed.matrix);
            let rest = rel.mul(&placed.matrix);
            self.pending[top].push(Pending { prim: placed.prim, rel: m, rest, mat, uv, owner: owner.clone() });
        }
        if fit {
            self.see_through[top] = true;
        }
        Ok(())
    }

    fn build(&mut self, top: usize, inst: &'a Value, path: Vec<String>, rel: M4) {
        self.groups.insert(path.join("."), (top, rel));
        if let Err(e) = self.draw_body(top, inst, &path, rel) {
            self.errors.push(format!("{}: {e}", ref_of(&path)));
        }
        for child in inst["children"].as_array().into_iter().flatten() {
            let mut p = path.clone();
            p.push(child["name"].as_str().unwrap_or("").to_string());
            if child["placement"].is_null() {
                self.errors.push(format!("{}: the scene message gives this child no placement", ref_of(&p)));
                continue;
            }
            let m = rel.mul(&placement(&child["placement"]));
            self.build(top, child, p, m);
        }
    }

    fn instance_at(&self, path: &[String]) -> Option<&'a Value> {
        let mut list = self.scene["instances"].as_array()?;
        let mut found = None;
        for name in path {
            let f = list.iter().find(|i| i["name"].as_str() == Some(name))?;
            found = Some(f);
            list = f["children"].as_array()?;
        }
        found
    }

    /// Every lead a pin ref reaches, through labels to any depth.
    fn leads_of(&self, pin_ref: &str) -> Vec<(Vec<String>, u64)> {
        let mut segs: Vec<String> = pin_ref.trim_start_matches('@').split('.').map(str::to_string).collect();
        let Some(pin) = segs.pop() else { return vec![] };
        let Some(owner) = self.instance_at(&segs) else { return vec![] };
        let part = self.part(owner["part"].as_str().unwrap_or(""));
        if let Some(leads) = part["leads"][&pin].as_array() {
            return leads.iter().filter_map(Value::as_u64).map(|l| (segs.clone(), l)).collect();
        }
        part["labels"][&pin]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .flat_map(|child| self.leads_of(&format!("{}.{child}", segs.join("."))))
            .collect()
    }
}

#[derive(Clone, Copy)]
struct WireEnd {
    at: V3,
    axis: V3,
}

const WIRE_RADIUS: f64 = 0.5;
const HOUSING: f64 = 14.0;
const INSERT: f64 = 2.5;
const STUB: f64 = 3.0;
const CLEARANCE: f64 = 1.5;
const TUCK: f64 = 0.5;
const LEAD_CLEAR: f64 = 2.54;
const SPAN_SAMPLES: usize = 17;
const ARCH_STEP: f64 = 1.0;
const PALETTE: [&str; 6] = ["#ff8a1e", "#f2d21b", "#2f9e44", "#2f5fd0", "#7b3ff0", "#f4f4f4"];

fn along(p: V3, axis: V3, d: f64) -> V3 {
    p + axis * d
}

fn on_polyline(points: &[V3], t: f64) -> V3 {
    let scaled = t * (points.len() - 1) as f64;
    let index = (libm::floor(scaled) as usize).min(points.len() - 2);
    let local = scaled - index as f64;
    let from = points[index];
    let to = points[index + 1];
    from + (to - from) * local
}

fn span(from: V3, to: V3, boxes: &[Box3], ends: [V3; 2], side: f64) -> Vec<V3> {
    let extreme = if side > 0.0 {
        boxes.iter().map(|b| b.max.y).fold(0.0, f64::max)
    } else {
        boxes.iter().map(|b| b.min.y).fold(0.0, f64::min)
    };
    let cap = extreme + side * 30.0;
    let start = if side > 0.0 { from.y.max(to.y) } else { from.y.min(to.y) };
    let lift = ((from - to).len() * 0.15).clamp(2.0, 12.0);
    let mut height = start + side * lift;
    let sample = |h: f64| -> Vec<V3> {
        let at = |t: f64| v3(from.x + (to.x - from.x) * t, h, from.z + (to.z - from.z) * t);
        let ctl = [from, at(0.25), at(0.75), to];
        (0..SPAN_SAMPLES).map(|i| on_polyline(&ctl, i as f64 / (SPAN_SAMPLES - 1) as f64)).collect()
    };
    let clears = |points: &[V3]| -> bool {
        for p in points {
            let near = |e: V3| (p.x - e.x).hypot(p.z - e.z) <= LEAD_CLEAR;
            if near(ends[0]) || near(ends[1]) {
                continue;
            }
            for b in boxes {
                let over = p.x >= b.min.x && p.x <= b.max.x && p.z >= b.min.z && p.z <= b.max.z;
                if !over {
                    continue;
                }
                let blocked = if side > 0.0 { p.y < b.max.y + CLEARANCE } else { p.y > b.min.y - CLEARANCE };
                if blocked {
                    return false;
                }
            }
        }
        true
    };
    let mut points = sample(height);
    while !clears(&points) && side * (cap - height) > 0.0 {
        height += side * ARCH_STEP;
        points = sample(height);
    }
    points
}

fn route_wire(ends: [WireEnd; 2], boxes: &[Box3]) -> Vec<V3> {
    let [s, f] = ends;
    let out = HOUSING - INSERT - TUCK;
    let so = along(s.at, s.axis, out);
    let fo = along(f.at, f.axis, out);
    let side = if s.axis.y + f.axis.y >= 0.0 { 1.0 } else { -1.0 };
    let mid = span(along(so, s.axis, STUB), along(fo, f.axis, STUB), boxes, [s.at, f.at], side);
    let mut pts = vec![so];
    pts.extend(mid);
    pts.push(fo);
    pts
}

/// three's centripetal CatmullRomCurve3.getPoint.
fn catmull_rom(points: &[V3], t: f64) -> V3 {
    let l = points.len();
    let p = (l - 1) as f64 * t;
    let mut ip = libm::floor(p) as usize;
    let mut weight = p - ip as f64;
    if weight == 0.0 && ip == l - 1 {
        ip = l - 2;
        weight = 1.0;
    }
    let p0 = if ip > 0 { points[ip - 1] } else { points[0] - (points[1] - points[0]) };
    let p1 = points[ip];
    let p2 = points[(ip + 1).min(l - 1)];
    let p3 = if ip + 2 < l { points[ip + 2] } else { points[l - 1] - (points[l - 2] - points[l - 1]) };
    let dt = |a: V3, b: V3| libm::pow((a - b).dot(a - b), 0.25);
    let mut dt0 = dt(p0, p1);
    let mut dt1 = dt(p1, p2);
    let mut dt2 = dt(p2, p3);
    if dt1 < 1e-4 {
        dt1 = 1.0;
    }
    if dt0 < 1e-4 {
        dt0 = dt1;
    }
    if dt2 < 1e-4 {
        dt2 = dt1;
    }
    let axis = |x0: f64, x1: f64, x2: f64, x3: f64| -> f64 {
        let mut t1 = (x1 - x0) / dt0 - (x2 - x0) / (dt0 + dt1) + (x2 - x1) / dt1;
        let mut t2 = (x2 - x1) / dt1 - (x3 - x1) / (dt1 + dt2) + (x3 - x2) / dt2;
        t1 *= dt1;
        t2 *= dt1;
        let c0 = x1;
        let c1 = t1;
        let c2 = -3.0 * x1 + 3.0 * x2 - 2.0 * t1 - t2;
        let c3 = 2.0 * x1 - 2.0 * x2 + t1 + t2;
        let w = weight;
        c0 + c1 * w + c2 * w * w + c3 * w * w * w
    };
    v3(axis(p0.x, p1.x, p2.x, p3.x), axis(p0.y, p1.y, p2.y, p3.y), axis(p0.z, p1.z, p2.z, p3.z))
}

fn tube(points: &[V3], radius: f64, mat: Material) -> Mesh {
    // Dense samples, then even steps along the arc, as TubeGeometry uses getPointAt.
    let dense: Vec<V3> = (0..=400).map(|i| catmull_rom(points, i as f64 / 400.0)).collect();
    let mut acc = vec![0.0];
    for w in dense.windows(2) {
        let last = *acc.last().unwrap_or(&0.0);
        acc.push(last + (w[1] - w[0]).len());
    }
    let total = *acc.last().unwrap_or(&1.0);
    let segments = (points.len() * 2).max(8) * 2;
    let at = |u: f64| -> V3 {
        let target = u * total;
        let i = acc.partition_point(|&a| a < target).clamp(1, dense.len() - 1);
        let (a, b) = (acc[i - 1], acc[i]);
        let k = if b > a { (target - a) / (b - a) } else { 0.0 };
        dense[i - 1] + (dense[i] - dense[i - 1]) * k
    };
    let centres: Vec<V3> = (0..=segments).map(|i| at(i as f64 / segments as f64)).collect();
    let tangent = |i: usize| -> V3 {
        let a = centres[i.saturating_sub(1)];
        let b = centres[(i + 1).min(segments)];
        (b - a).norm()
    };
    // Parallel transport frames.
    let t0 = tangent(0);
    let pick = if t0.x.abs() <= t0.y.abs() && t0.x.abs() <= t0.z.abs() {
        v3(1.0, 0.0, 0.0)
    } else if t0.y.abs() <= t0.z.abs() {
        v3(0.0, 1.0, 0.0)
    } else {
        v3(0.0, 0.0, 1.0)
    };
    let mut normal = t0.cross(pick).norm();
    let radial = 8;
    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut prev_t = t0;
    for (i, c) in centres.iter().enumerate() {
        let t = tangent(i);
        let axis = prev_t.cross(t);
        if axis.len() > 1e-9 {
            // Rotate the normal by the turn from prev_t to t.
            let a = axis.norm();
            let angle = libm::acos(prev_t.dot(t).clamp(-1.0, 1.0));
            let (s, co) = (libm::sin(angle), libm::cos(angle));
            normal = normal * co + a.cross(normal) * s + a * (a.dot(normal) * (1.0 - co));
        }
        prev_t = t;
        let binormal = t.cross(normal).norm();
        for j in 0..=radial {
            let v = j as f64 / radial as f64 * std::f64::consts::TAU;
            let (s, co) = (libm::sin(v), libm::cos(v));
            let n = (normal * co + binormal * s).norm();
            pos.push((*c + n * radius).f32());
            nrm.push(n.f32());
        }
    }
    let mut idx = Vec::new();
    let row = (radial + 1) as u32;
    for i in 0..segments as u32 {
        for j in 0..radial as u32 {
            let a = i * row + j;
            let b = (i + 1) * row + j;
            let c = (i + 1) * row + j + 1;
            let d = i * row + j + 1;
            idx.extend_from_slice(&[a, d, b, b, d, c]);
        }
    }
    Mesh { pos, nrm, uv: Vec::new(), idx, mat }
}

fn housing(end: WireEnd) -> Mesh {
    let (hw, hh) = (2.5 / 2.0, HOUSING / 2.0);
    let turn = quat_from_units(v3(0.0, 1.0, 0.0), end.axis);
    let m = M4::translate(along(end.at, end.axis, HOUSING / 2.0 - INSERT)).mul(&turn);
    let faces: [(V3, V3, V3); 6] = [
        (v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0)),
        (v3(-1.0, 0.0, 0.0), v3(0.0, 0.0, 1.0), v3(0.0, 1.0, 0.0)),
        (v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0), v3(1.0, 0.0, 0.0)),
        (v3(0.0, -1.0, 0.0), v3(1.0, 0.0, 0.0), v3(0.0, 0.0, 1.0)),
        (v3(0.0, 0.0, 1.0), v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0)),
        (v3(0.0, 0.0, -1.0), v3(0.0, 1.0, 0.0), v3(1.0, 0.0, 0.0)),
    ];
    let half = v3(hw, hh, hw);
    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut idx = Vec::new();
    for (n, u, w) in faces {
        let base = pos.len() as u32;
        let scale = |v: V3| v3(v.x * half.x, v.y * half.y, v.z * half.z);
        let c = scale(n);
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = c + scale(u) * a + scale(w) * b;
            pos.push(m.point(p).f32());
            nrm.push(m.dir(n).norm().f32());
        }
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let mut mat = Material::plastic(hex_linear("#161616"), 0.55);
    mat.double_sided = true;
    Mesh { pos, nrm, uv: Vec::new(), idx, mat }
}

pub fn build(scene: &Value, frame: &Value, models: &HashMap<String, Result<Glb, String>>) -> Built {
    let instances: Vec<&Value> = scene["instances"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let mut b = Builder {
        scene,
        frame,
        models,
        groups: HashMap::new(),
        pending: (0..instances.len()).map(|_| Vec::new()).collect(),
        see_through: vec![false; instances.len()],
        errors: Vec::new(),
    };
    for (i, inst) in instances.iter().enumerate() {
        if inst.get("mount").is_some_and(|m| !m.is_null()) {
            b.errors.push(format!("@{}: mount is not drawn by the spike", inst["name"].as_str().unwrap_or("")));
        }
        b.build(i, inst, vec![inst["name"].as_str().unwrap_or("").to_string()], M4::I);
    }
    // Footprints in the part frame, then the row for unplaced parts.
    let footprint = |top: &M4, list: &[Pending]| -> (f64, f64, f64, f64) {
        let mut bx = Box3::empty();
        for p in list {
            let (lo, hi) = glb::bounds(&p.prim.pos);
            let m = top.mul(&p.rest);
            for k in 0..8 {
                bx.add(m.point(v3(if k & 1 == 0 { lo.x } else { hi.x }, if k & 2 == 0 { lo.y } else { hi.y }, if k & 4 == 0 { lo.z } else { hi.z })));
            }
        }
        if bx.is_empty() { (0.0, 0.0, 0.0, 0.0) } else { (bx.min.x, bx.min.y, bx.max.x, bx.max.y) }
    };
    let mut tops: Vec<M4> = vec![M4::I; instances.len()];
    let mut placed = Vec::new();
    let mut unplaced = Vec::new();
    for (i, inst) in instances.iter().enumerate() {
        if inst["placement"].is_null() {
            unplaced.push(i);
        } else {
            tops[i] = placement(&inst["placement"]);
            placed.push(footprint(&tops[i], &b.pending[i]));
        }
    }
    let mut cursor = if placed.is_empty() { 0.0 } else { placed.iter().map(|f| f.2).fold(f64::NEG_INFINITY, f64::max) + 8.0 };
    for &i in &unplaced {
        let f = footprint(&M4::I, &b.pending[i]);
        let x = cursor - f.0;
        cursor += f.2 - f.0 + 8.0;
        tops[i] = M4::translate(v3(x, -(f.1 + f.3) / 2.0, 0.0));
    }

    let t3 = to_three();
    let mut meshes = Vec::new();
    let mut drawn = Vec::new();
    let mut top_boxes = Vec::new();
    let mut solid = Vec::new();
    let mut parts: HashMap<String, Box3> = HashMap::new();
    for (i, list) in b.pending.iter().enumerate() {
        let mut tb = Box3::empty();
        for p in list {
            let m = t3.mul(&tops[i]).mul(&p.rel);
            let nm = m.normal_matrix();
            let pos: Vec<[f32; 3]> = p.prim.pos.iter().map(|q| m.point(v3(q[0] as f64, q[1] as f64, q[2] as f64)).f32()).collect();
            let nrm: Vec<[f32; 3]> = if p.prim.nrm.len() == p.prim.pos.len() {
                p.prim.nrm.iter().map(|q| nm.dir(v3(q[0] as f64, q[1] as f64, q[2] as f64)).norm().f32()).collect()
            } else {
                vec![[0.0, 1.0, 0.0]; pos.len()]
            };
            let (lo, hi) = glb::bounds(&p.prim.pos);
            let rest = t3.mul(&tops[i]).mul(&p.rest);
            let mut mb = Box3::empty();
            for k in 0..8 {
                mb.add(rest.point(v3(if k & 1 == 0 { lo.x } else { hi.x }, if k & 2 == 0 { lo.y } else { hi.y }, if k & 4 == 0 { lo.z } else { hi.z })));
            }
            tb.union(&mb);
            drawn.push(mb);
            parts.entry(p.owner.clone()).or_insert_with(Box3::empty).union(&mb);
            meshes.push(Mesh { pos, nrm, uv: p.uv.clone(), idx: p.prim.idx.clone(), mat: p.mat.clone() });
        }
        if tb.is_empty() {
            tb = Box3 { min: t3.mul(&tops[i]).point(V3::default()), max: t3.mul(&tops[i]).point(V3::default()) };
        }
        top_boxes.push(tb);
        if !b.see_through[i] {
            solid.push(tb);
        }
    }

    let mut wire_boxes = Vec::new();
    let mut wire_ends = Vec::new();
    let jumpers = scene["wires"].as_array().into_iter().flatten().filter(|w| w["kind"].as_str() == Some("jumper"));
    for (index, wire) in jumpers.enumerate() {
        let names: Vec<&str> = wire["ends"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let result = (|| -> Result<(), String> {
            let mut sides = Vec::new();
            for end in &names {
                let leads = b.leads_of(end);
                if leads.is_empty() {
                    return Err(format!("\"{end}\" reaches no lead"));
                }
                let mut list = Vec::new();
                for (path, lead) in leads {
                    let key = path.join(".");
                    let (top, rel) = *b.groups.get(&key).ok_or(format!("@{key}: no group"))?;
                    let inst = b.instance_at(&path).ok_or("no instance")?;
                    let part = b.part(inst["part"].as_str().unwrap_or(""));
                    let anchor = part["anchors"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|a| a["lead"].as_u64() == Some(lead))
                        .ok_or(format!("@{key}: no anchor for lead {lead}"))?;
                    let g = t3.mul(&tops[top]).mul(&rel);
                    list.push(WireEnd { at: g.point(vec3(&anchor["at"])), axis: g.dir(vec3(&anchor["axis"])).norm() });
                }
                sides.push(list);
            }
            let (a, c) = (&sides[0], &sides[1]);
            let mut best = None;
            let mut best_d = f64::INFINITY;
            for x in a {
                for y in c {
                    let d = (x.at - y.at).len();
                    if d < best_d {
                        best_d = d;
                        best = Some([*x, *y]);
                    }
                }
            }
            let ends = best.ok_or("no ends")?;
            let path = route_wire(ends, &solid);
            let colour = hex_linear(wire["color"].as_str().unwrap_or(PALETTE[index % PALETTE.len()]));
            let mut wb = Box3::empty();
            for p in &path {
                wb.add(*p);
            }
            wire_boxes.push(wb);
            let mut insulation = Material::plastic(colour, 0.38);
            insulation.double_sided = true;
            meshes.push(tube(&path, WIRE_RADIUS, insulation));
            meshes.push(housing(ends[0]));
            meshes.push(housing(ends[1]));
            for (k, e) in ends.iter().enumerate() {
                let top = along(e.at, e.axis, HOUSING - INSERT);
                wire_ends.push(WireEndLabel { at: top, text: names[k].to_string(), colour });
            }
            Ok(())
        })();
        if let Err(e) = result {
            b.errors.push(format!("wire {}: {e}", names.join(" - ")));
        }
    }
    let tops_named = instances.iter().zip(&top_boxes).map(|(inst, bx)| (format!("@{}", inst["name"].as_str().unwrap_or("")), *bx)).collect();
    drawn.extend(wire_boxes.iter().copied());
    let mut boxes = top_boxes;
    boxes.extend(wire_boxes);
    let mut parts: Vec<(String, Box3)> = parts.into_iter().map(|(k, v)| (format!("@{k}"), v)).collect();
    parts.sort_by(|a, b| a.0.cmp(&b.0));
    Built { meshes, boxes, drawn, errors: b.errors, tops: tops_named, wire_ends, parts }
}
