//! Turns a `scene` message's built scene and a `frame` into meshes in the viewer's world, as
//! the viewer's `draw.ts`, `pose.ts` and `wire-mesh.tsx` do: each instance's body placed and
//! coloured as the session built it, posed as the frame shows it, and each jumper as a tube
//! with a housing at each end. The world is in mm, +Y up.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;

use crate::math::{Box3, M4, V3, hex_linear, luminance, srgb_to_linear, v3};
use crate::model::{DEFAULT_FINISH, Model};

/// How much of its plastic's colour an unlit LED shows, as the viewer's `UNLIT`.
const UNLIT: f32 = 0.3;
/// How opaque a printed part draws in the viewer's see-through look.
const SEE_THROUGH: f32 = 0.3;

/// The light an LED behind a milky body throws on the table, for each mm its light reaches along
/// the body, as the viewer's `TABLE_LIGHT`.
const TABLE_LIGHT: f64 = 1.8;

/// A screen's image, linear RGB, rows top to bottom.
pub(crate) struct Image {
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) px: Vec<[f32; 3]>,
}

/// A milky body's light, as the session's `built.diffuse` says to mix it.
pub(crate) struct Milky {
    share: f64,
    lamps: Vec<Lamp>,
}

/// An LED behind a milky body, in the viewer's world.
struct Lamp {
    /// Where its light lands on the body, the way it goes, and how far it runs from there.
    at: V3,
    way: V3,
    reach: f64,
    /// Its colour as its face shows it, and the light it gives.
    face: [f32; 3],
    light: [f32; 3],
}

impl Milky {
    /// What the body shows at `p`.
    pub(crate) fn body(&self, p: V3) -> [f32; 3] {
        self.sum(|lamp| {
            let d = p - lamp.at;
            let part = self.share * libm::exp(-d.dot(d) / (2.0 * lamp.reach * lamp.reach));
            lamp.face.map(|c| c * part as f32)
        })
    }

    /// The light that falls on the table at `p`.
    pub(crate) fn table(&self, p: V3) -> [f32; 3] {
        self.sum(|lamp| {
            let d = p - lamp.at;
            let to = d.norm();
            let part = TABLE_LIGHT * lamp.reach * (1.0 + to.dot(lamp.way)) * (-to.y).max(0.0)
                / (d.dot(d) + lamp.reach * lamp.reach);
            lamp.light.map(|c| c * part as f32)
        })
    }

    fn sum(&self, of: impl Fn(&Lamp) -> [f32; 3]) -> [f32; 3] {
        self.lamps
            .iter()
            .map(of)
            .fold([0.0; 3], |a, b| [a[0] + b[0], a[1] + b[1], a[2] + b[2]])
    }
}

/// How a mesh adds to the bloom.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Bloom {
    None,
    /// An LED lit at or past its full current, which blooms by its luminance past 1.
    Threshold,
    /// An addressable LED, which blooms its own light, its colour times its duty.
    Pixel([f32; 3]),
}

#[derive(Clone)]
pub(crate) struct Material {
    /// Linear RGB.
    pub(crate) base: [f32; 3],
    pub(crate) metallic: f32,
    pub(crate) roughness: f32,
    pub(crate) emissive: [f32; 3],
    pub(crate) bloom: Bloom,
    /// A screen's glass, and how much of its light it gives.
    pub(crate) screen: Option<(Arc<Image>, f32)>,
    pub(crate) milky: Option<Arc<Milky>>,
    pub(crate) opacity: f32,
    pub(crate) double_sided: bool,
}

impl Material {
    pub(crate) fn plastic(base: [f32; 3], roughness: f32) -> Material {
        Material {
            base,
            metallic: 0.0,
            roughness,
            emissive: [0.0; 3],
            bloom: Bloom::None,
            screen: None,
            milky: None,
            opacity: 1.0,
            double_sided: false,
        }
    }
}

pub(crate) struct Mesh {
    pub(crate) pos: Vec<[f32; 3]>,
    pub(crate) nrm: Vec<[f32; 3]>,
    /// Empty unless the mesh shows a screen.
    pub(crate) uv: Vec<[f32; 2]>,
    pub(crate) idx: Vec<u32>,
    pub(crate) mat: Material,
    /// The mesh belongs to a printed part checked by its mesh, such as a case.
    pub(crate) printed: bool,
    /// Where a part's mesh sits, for the framing and the labels. None for a wire's.
    pub(crate) of: Option<Of>,
    /// The wire a tube or a housing belongs to, by its place in the session's wires.
    pub(crate) wire: Option<usize>,
    /// It casts a shadow.
    pub(crate) casts: bool,
}

/// Where a part's mesh sits.
#[derive(Clone, Copy)]
pub(crate) struct Of {
    /// Its box at rest, which the camera frames.
    pub(crate) rest: Box3,
    /// Its box as the frame poses it.
    pub(crate) posed: Box3,
    /// Its top-level instance, by its place in [`Drawn::top_names`].
    pub(crate) top: Option<usize>,
}

/// The scene drawn.
pub(crate) struct Drawn {
    pub(crate) meshes: Vec<Mesh>,
    /// Each milky body with an LED behind it, whose light falls on the table.
    pub(crate) milky: Vec<Arc<Milky>>,
    /// The session's boxes, one per top-level instance and per wire, which place the lights
    /// and the floor.
    pub(crate) boxes: Vec<Box3>,
    /// One box per wire, which the camera frames after the meshes' boxes at rest.
    pub(crate) wire_boxes: Vec<Box3>,
    /// Each instance's ref with the box of its body and every instance under it.
    pub(crate) parts: Vec<(String, Box3)>,
    /// Each top-level instance's ref, for part labels.
    pub(crate) top_names: Vec<String>,
    /// Each wire end, at the top of its housing, with the scene's name for it and its colour.
    pub(crate) ends: Vec<(V3, String, [f32; 3])>,
    /// What could not be drawn as the scene says, one line each.
    pub(crate) errors: Vec<String>,
}

impl Drawn {
    /// Turns the scene over about its left to right line, as the viewer's `turnOver`.
    /// Returns where a point goes.
    pub(crate) fn turn_over(&mut self) -> impl Fn(V3) -> V3 + use<> {
        let mut all = Box3::EMPTY;
        for b in &self.boxes {
            all.union(b);
        }
        let (y, z) = (all.min.y + all.max.y, all.min.z + all.max.z);
        let at = move |p: V3| v3(p.x, y - p.y, z - p.z);
        let turn = |b: &mut Box3| {
            if !b.is_empty() {
                (b.min, b.max) = (
                    v3(b.min.x, y - b.max.y, z - b.max.z),
                    v3(b.max.x, y - b.min.y, z - b.min.z),
                );
            }
        };
        for mesh in &mut self.meshes {
            for p in &mut mesh.pos {
                *p = at(V3::of(*p)).f32();
            }
            for n in &mut mesh.nrm {
                *n = [n[0], -n[1], -n[2]];
            }
            if let Some(of) = &mut mesh.of {
                turn(&mut of.rest);
                turn(&mut of.posed);
            }
        }
        self.boxes.iter_mut().for_each(turn);
        self.wire_boxes.iter_mut().for_each(turn);
        self.parts.iter_mut().for_each(|(_, b)| turn(b));
        self.ends.iter_mut().for_each(|end| end.0 = at(end.0));
        at
    }

    /// One box per part's mesh at rest, then one per wire, which the camera frames, as the
    /// viewer's `drawnBoxes`. With no part's mesh it is the session's boxes.
    pub(crate) fn framed(&self) -> Vec<Box3> {
        let mut framed: Vec<Box3> = self
            .meshes
            .iter()
            .filter_map(|m| m.of.map(|of| of.rest))
            .collect();
        if framed.is_empty() {
            return self.boxes.clone();
        }
        framed.extend(self.wire_boxes.iter().copied());
        framed
    }

    /// The box of every mesh as it stands, for how near and how far a camera must see.
    pub(crate) fn extent(&self) -> Vec<Box3> {
        let posed = self.meshes.iter().filter_map(|m| m.of.map(|of| of.posed));
        posed.chain(self.wire_boxes.iter().copied()).collect()
    }

    /// Each top-level instance's ref with the box of the meshes it and every instance under it
    /// draw, for part labels.
    pub(crate) fn tops(&self) -> Vec<(String, Box3)> {
        let mut boxes = vec![Box3::EMPTY; self.top_names.len()];
        for of in self.meshes.iter().filter_map(|m| m.of) {
            if let Some(b) = of.top.and_then(|t| boxes.get_mut(t)) {
                b.union(&of.posed);
            }
        }
        self.top_names.iter().cloned().zip(boxes).collect()
    }
}

/// The one turn from the part frame into the viewer's world: part (x, y, z) lands at world
/// (x, z, -y).
fn to_world() -> M4 {
    M4([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

fn vec3(v: &Value) -> V3 {
    let f = |i: usize| v.get(i).and_then(Value::as_f64).unwrap_or(0.0);
    v3(f(0), f(1), f(2))
}

fn matrix(v: &Value) -> M4 {
    let mut e = [0.0; 16];
    for (slot, item) in e.iter_mut().zip(v.as_array().into_iter().flatten()) {
        *slot = item.as_f64().unwrap_or(0.0);
    }
    M4::columns(&e)
}

fn decode_base64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// `base` scaled to luminance 1, the bloom's threshold, as the viewer's `glowColour`.
fn glow_colour(base: [f32; 3]) -> [f32; 3] {
    let l = luminance(base);
    if l > 0.0 {
        base.map(|c| c / l)
    } else {
        [1.0; 3]
    }
}

/// A turn angle wrapped into (-pi, pi], as the viewer's `wrapAngle`.
fn wrap(radians: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let pi = std::f64::consts::PI;
    let wrapped = ((radians + pi) % tau + tau) % tau - pi;
    if wrapped == -pi { pi } else { wrapped }
}

/// What the frame shows for one instance's glow, screen and pose.
struct Frame<'a> {
    frame: &'a Value,
}

impl Frame<'_> {
    fn number(&self, key: &str, channel: i64) -> Option<f64> {
        let channel = usize::try_from(channel).ok()?;
        self.frame[key].get(channel).and_then(Value::as_f64)
    }
}

/// How the body of one instance draws.
struct Body<'a> {
    model: &'a Model,
    /// Each node's transform in its group's frame, posed as the frame shows it, by node.
    frames: Vec<M4>,
    /// The same at rest, which the camera frames, as the viewer frames the scene before any
    /// frame poses it.
    rest: Vec<M4>,
    /// Each mesh's look, by node and the primitive's place in it.
    looks: BTreeMap<(usize, usize), Material>,
    /// Each node under a screen's glass, with the image it shows and its light.
    glass: BTreeMap<usize, (Option<Arc<Image>>, f32)>,
    /// Each glowing mesh's colour and how bright it looks, 1 at an LED's full light.
    lit: BTreeMap<(usize, usize), ([f32; 3], f32)>,
    /// The body applied what the build set, else it draws as its GLB loaded.
    applied: bool,
    printed: bool,
}

impl<'a> Body<'a> {
    /// The body as its GLB loaded, with nothing the build set applied.
    fn loaded(model: &'a Model) -> Body<'a> {
        let mut looks = BTreeMap::new();
        for (at, node) in model.tree.nodes.iter().enumerate() {
            for (k, &(mesh, prim)) in node.primitives.iter().enumerate() {
                let finish = model.meshes[&(mesh, prim)]
                    .material
                    .and_then(|m| model.finishes.get(m))
                    .copied()
                    .unwrap_or(DEFAULT_FINISH);
                looks.insert(
                    (at, k),
                    Material {
                        base: [finish.base[0], finish.base[1], finish.base[2]],
                        metallic: finish.metallic,
                        roughness: finish.roughness,
                        emissive: [0.0; 3],
                        bloom: Bloom::None,
                        screen: None,
                        milky: None,
                        opacity: if finish.blend { finish.base[3] } else { 1.0 },
                        double_sided: finish.double_sided,
                    },
                );
            }
        }
        Body {
            model,
            frames: Vec::new(),
            rest: Vec::new(),
            looks,
            glass: BTreeMap::new(),
            lit: BTreeMap::new(),
            applied: false,
            printed: false,
        }
    }

    /// The node `name` of a body that applied the build, as the viewer finds nodes to pose
    /// and to hang parts on.
    fn node(&self, name: &str) -> Option<usize> {
        if self.applied {
            self.model.node(name)
        } else {
            None
        }
    }
}

/// Each node under `node`, `node` first.
fn under(model: &Model, node: usize) -> Vec<usize> {
    let mut out = vec![node];
    let mut k = 0;
    while k < out.len() {
        out.extend(model.tree.nodes[out[k]].children.iter().copied());
        k += 1;
    }
    out
}

/// Each mesh under `node`, by its node and the primitive's place in it.
fn keys(model: &Model, node: usize) -> Vec<(usize, usize)> {
    under(model, node)
        .into_iter()
        .flat_map(|at| (0..model.tree.nodes[at].primitives.len()).map(move |k| (at, k)))
        .collect()
}

fn index_of(value: &Value) -> Option<usize> {
    value.as_u64().and_then(|n| usize::try_from(n).ok())
}

/// Each instance's group in the world, posed or at rest, under what holds it.
struct Groups<'s> {
    instances: &'s [&'s Value],
    world: M4,
    posed: Vec<Option<M4>>,
    rest: Vec<Option<M4>>,
}

impl Groups<'_> {
    fn of(
        &mut self,
        index: usize,
        bodies: &[Option<Body>],
        at_rest: bool,
        depth: usize,
        errors: &mut Vec<String>,
    ) -> M4 {
        let memo = if at_rest { &self.rest } else { &self.posed };
        if let Some(m) = memo[index] {
            return m;
        }
        let instance = self.instances[index];
        let own = matrix(&instance["matrix"]);
        let on = &instance["on"];
        let above = match index_of(&on["instance"]) {
            Some(parent) if parent < self.instances.len() && depth < self.instances.len() => {
                let group = self.of(parent, bodies, at_rest, depth + 1, errors);
                match on["node"].as_str() {
                    None => group,
                    Some(name) => {
                        let body = bodies[parent].as_ref();
                        match body.and_then(|b| Some((b, b.node(name)?))) {
                            Some((body, n)) => group.mul(if at_rest {
                                &body.rest[n]
                            } else {
                                &body.frames[n]
                            }),
                            None => {
                                if !at_rest {
                                    errors.push(format!(
                                        "@{}: the viewer found no node \"{name}\" to hang it on",
                                        instance["path"].as_str().unwrap_or("")
                                    ));
                                }
                                self.world
                            }
                        }
                    }
                }
            }
            _ => self.world,
        };
        let m = above.mul(&own);
        if at_rest {
            self.rest[index] = Some(m);
        } else {
            self.posed[index] = Some(m);
        }
        m
    }
}

/// Draws the built scene of `scene` as `frame` shows it, from the parts' models by URL.
pub(crate) fn draw(
    scene: &Value,
    frame: &Value,
    models: &BTreeMap<String, Result<Model, String>>,
) -> Drawn {
    let built = &scene["built"];
    let live = Frame { frame };
    let mut errors: Vec<String> = built["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    let instances: Vec<&Value> = built["instances"]
        .as_array()
        .map_or(Vec::new(), |a| a.iter().collect());

    // Each instance's body, with the build's colours, glows and screens applied.
    let mut bodies: Vec<Option<Body>> = Vec::new();
    for instance in &instances {
        let path = instance["path"].as_str().unwrap_or("");
        let part = instance["part"].as_str().unwrap_or("");
        let Some(url) = scene["parts"][part]["model"].as_str() else {
            bodies.push(None);
            continue;
        };
        let model = match models.get(url) {
            Some(Ok(model)) => model,
            other => {
                // The session read the model, and the drawing reads it apart, so a model the
                // drawing could not read is an error here too.
                if instance["error"].is_null() {
                    let why = match other {
                        Some(Err(why)) => why.clone(),
                        _ => format!("model {url} is not loaded"),
                    };
                    errors.push(format!("@{path}: {why}"));
                }
                bodies.push(None);
                continue;
            }
        };
        let mut body = Body::loaded(model);
        if instance["error"].is_null() {
            let mut applied = Body::loaded(model);
            applied.applied = true;
            match apply(&mut applied, instance, &live) {
                Ok(()) => body = applied,
                Err(why) => errors.push(format!("@{path}: {why}")),
            }
        }
        bodies.push(Some(body));
    }

    // Each node's posed transform in its group's frame. A slide moves a node while its switch
    // is closed, and each turn turns it about its own origin, in the order the build lists
    // them, so two turns of one node compose.
    let mut shifts: BTreeMap<(usize, usize), V3> = BTreeMap::new();
    let mut turns: BTreeMap<(usize, usize), M4> = BTreeMap::new();
    let find =
        |bodies: &[Option<Body>], instance: &Value, name: &Value| -> Option<(usize, usize)> {
            let at = index_of(instance)?;
            Some((at, bodies.get(at)?.as_ref()?.node(name.as_str()?)?))
        };
    for slide in built["slides"].as_array().into_iter().flatten() {
        let Some(key) = find(&bodies, &slide["instance"], &slide["node"]) else {
            continue;
        };
        let channel = slide["channel"].as_i64().unwrap_or(-1);
        if live.number("switches", channel) == Some(1.0) {
            shifts.insert(key, vec3(&slide["delta"]));
        }
    }
    for slider in built["sliders"].as_array().into_iter().flatten() {
        let Some(key) = find(&bodies, &slider["instance"], &slider["node"]) else {
            continue;
        };
        let number = |field: &str| slider[field].as_f64().unwrap_or(0.0);
        let value = live
            .number("params", slider["channel"].as_i64().unwrap_or(-1))
            .unwrap_or(number("value"));
        // The model draws the node halfway.
        let at = (value - number("min")) / (number("max") - number("min")) - 0.5;
        shifts.insert(key, vec3(&slider["delta"]) * at);
    }
    for turn in built["turns"].as_array().into_iter().flatten() {
        let Some(key) = find(&bodies, &turn["instance"], &turn["node"]) else {
            continue;
        };
        let channel = turn["channel"].as_i64().unwrap_or(-1);
        let own = turn["value"].as_f64().unwrap_or(0.0);
        let value = if turn["horn"].as_bool() == Some(true) {
            live.number("horn_deg", channel)
        } else {
            live.number("params", channel)
        }
        .unwrap_or(own);
        let per = turn["per"].as_f64().unwrap_or(0.0);
        let zero = turn["zero"].as_f64().unwrap_or(0.0);
        let q = M4::axis_angle(vec3(&turn["axis"]), wrap(value * per + zero));
        let at = turns.entry(key).or_insert(M4::I);
        *at = q.mul(at);
    }
    for (index, body) in bodies.iter_mut().enumerate() {
        let Some(body) = body else { continue };
        let count = body.model.tree.nodes.len();
        let (mut frames, mut rest) = (vec![M4::I; count], vec![M4::I; count]);
        for (at, parent) in body.model.walk() {
            let local = body.model.local(at);
            let mut posed = local;
            if let Some(turn) = turns.get(&(index, at)) {
                let o = local.origin();
                posed = M4::translate(o)
                    .mul(turn)
                    .mul(&M4::translate(-o))
                    .mul(&local);
            }
            if let Some(shift) = shifts.get(&(index, at)) {
                posed = M4::translate(*shift).mul(&posed);
            }
            frames[at] = parent
                .map_or(Model::body_scale(), |p| frames[p])
                .mul(&posed);
            rest[at] = parent.map_or(Model::body_scale(), |p| rest[p]).mul(&local);
        }
        body.frames = frames;
        body.rest = rest;
    }

    let mut groups = Groups {
        instances: &instances,
        world: to_world(),
        posed: vec![None; instances.len()],
        rest: vec![None; instances.len()],
    };
    for index in 0..instances.len() {
        groups.of(index, &bodies, false, 0, &mut errors);
        groups.of(index, &bodies, true, 0, &mut Vec::new());
    }

    // Each milky body, and the LEDs behind it, which show through it and not by their own halo.
    let mut milky = Vec::new();
    for body in built["diffuse"].as_array().into_iter().flatten() {
        let Some((index, node)) = find(&bodies, &body["instance"], &body["node"]) else {
            continue;
        };
        let group = groups.posed[index].unwrap_or(groups.world);
        let mut lamps = Vec::new();
        for lamp in body["lamps"].as_array().into_iter().flatten() {
            let Some((led, lens)) = find(&bodies, &lamp["instance"], &lamp["node"]) else {
                continue;
            };
            let Some(led) = bodies[led].as_mut() else {
                continue;
            };
            let mut shown = ([0.0; 3], 0.0);
            for key in keys(led.model, lens) {
                shown = led.lit.get(&key).copied().unwrap_or(shown);
                if let Some(look) = led.looks.get_mut(&key) {
                    look.bloom = Bloom::None;
                }
            }
            let (colour, intensity) = (shown.0, shown.1.min(1.0));
            lamps.push(Lamp {
                at: group.point(vec3(&lamp["at"])),
                way: group.dir(vec3(&lamp["way"])).norm(),
                reach: lamp["reach"].as_f64().unwrap_or(1.0),
                face: colour.map(|c| c * intensity),
                light: colour.map(|c| c * srgb_to_linear(intensity)),
            });
        }
        let light = Arc::new(Milky {
            share: body["share"].as_f64().unwrap_or(0.0),
            lamps,
        });
        if let Some(body) = bodies[index].as_mut() {
            for key in keys(body.model, node) {
                if let Some(look) = body.looks.get_mut(&key) {
                    look.base = look.base.map(|c| c * UNLIT);
                    look.opacity = 1.0;
                    look.milky = Some(light.clone());
                }
            }
        }
        milky.push(light);
    }

    // An instance's top-level instance is the nearest at or above it. A top-level instance's
    // label box leaves out other top-level instances hung under it.
    let parent_of =
        |at: usize| index_of(&instances[at]["on"]["instance"]).filter(|&p| p < instances.len());
    let is_top = |at: usize| !instances[at]["path"].as_str().unwrap_or("").contains('.');
    let path = |at: usize| format!("@{}", instances[at]["path"].as_str().unwrap_or(""));
    let tops: Vec<usize> = (0..instances.len()).filter(|&at| is_top(at)).collect();
    let top_of: Vec<Option<usize>> = (0..instances.len())
        .map(|index| {
            let mut at = index;
            for _ in 0..=instances.len() {
                if is_top(at) {
                    return tops.iter().position(|&t| t == at);
                }
                at = parent_of(at)?;
            }
            None
        })
        .collect();
    let mut meshes = Vec::new();
    // Each instance's own meshes' box, posed.
    let mut own_boxes = vec![Box3::EMPTY; instances.len()];
    for (index, body) in bodies.iter().enumerate() {
        let Some(body) = body else { continue };
        let group = groups.posed[index].unwrap_or(groups.world);
        let rest_group = groups.rest[index].unwrap_or(groups.world);
        for (at, node) in body.model.tree.nodes.iter().enumerate() {
            for (k, &(mesh, prim)) in node.primitives.iter().enumerate() {
                let Some(look) = body.looks.get(&(at, k)) else {
                    continue;
                };
                let prim = &body.model.meshes[&(mesh, prim)];
                let m = group.mul(&body.frames[at]);
                let nm = m.normal_matrix();
                // A soldered leg is cut at `trim`, in the group's frame.
                let trim = instances[index]["trim"].as_f64().unwrap_or(f64::MIN);
                let pos: Vec<[f32; 3]> = (prim.pos.iter())
                    .map(|p| {
                        let p = body.frames[at].point(V3::of(*p));
                        group.point(v3(p.x, p.y, p.z.max(trim))).f32()
                    })
                    .collect();
                let nrm: Vec<[f32; 3]> = if prim.nrm.len() == prim.pos.len() {
                    prim.nrm
                        .iter()
                        .map(|n| nm.dir(V3::of(*n)).norm().f32())
                        .collect()
                } else {
                    vec![[0.0, 1.0, 0.0]; pos.len()]
                };
                let mut local = Box3::EMPTY;
                for p in &prim.pos {
                    local.add(V3::of(*p));
                }
                let mut rest = local.transformed(&rest_group.mul(&body.rest[at]));
                let mut posed = local.transformed(&m);
                if trim > f64::MIN {
                    posed = Box3::EMPTY;
                    pos.iter().for_each(|p| posed.add(V3::of(*p)));
                    rest = posed;
                }
                own_boxes[index].union(&posed);
                let mut look = look.clone();
                let mut uv = Vec::new();
                if let Some((image, light)) = body.glass.get(&at) {
                    // The glass maps flat onto its top face: u along +x and v down from +y,
                    // across the mesh's bounds.
                    let w = (local.max.x - local.min.x).max(f64::EPSILON);
                    let d = (local.max.y - local.min.y).max(f64::EPSILON);
                    uv = prim
                        .pos
                        .iter()
                        .map(|p| {
                            [
                                ((f64::from(p[0]) - local.min.x) / w) as f32,
                                ((local.max.y - f64::from(p[1])) / d) as f32,
                            ]
                        })
                        .collect();
                    look.screen = image.clone().map(|image| (image, *light));
                }
                meshes.push(Mesh {
                    pos,
                    nrm,
                    uv,
                    idx: prim.idx.clone(),
                    // A printed shade is solid, so its light shows.
                    printed: body.printed && look.milky.is_none(),
                    mat: look,
                    of: Some(Of {
                        rest,
                        posed,
                        top: top_of[index],
                    }),
                    wire: None,
                    casts: true,
                });
            }
        }
    }
    // An instance's box holds its own meshes and those of each instance under it.
    let mut part_boxes = own_boxes.clone();
    for index in 0..instances.len() {
        let mut at = index;
        for _ in 0..=instances.len() {
            let Some(parent) = parent_of(at) else { break };
            part_boxes[parent].union(&own_boxes[index]);
            at = parent;
        }
    }
    let parts = (0..instances.len())
        .map(|at| (path(at), part_boxes[at]))
        .collect();
    let top_names = tops.iter().map(|&at| path(at)).collect();

    // The wires, as the viewer's `WireMesh` draws them.
    let mut ends = Vec::new();
    let mut wire_boxes = Vec::new();
    for (index, wire) in (built["wires"].as_array().into_iter().flatten()).enumerate() {
        let first = meshes.len();
        let points: Vec<V3> = wire["points"]
            .as_array()
            .into_iter()
            .flatten()
            .map(vec3)
            .collect();
        if points.len() < 2 {
            continue;
        }
        let colour = hex_linear(wire["colour"].as_str().unwrap_or("#ffffff"));
        let mut b = Box3::EMPTY;
        for p in &points {
            b.add(*p);
        }
        wire_boxes.push(b);
        meshes.push(crate::wire::tube(&points, Material::plastic(colour, 0.38)));
        let names: Vec<&str> = wire["between"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        for (k, end) in wire["ends"].as_array().into_iter().flatten().enumerate() {
            let (at, axis) = (vec3(&end["at"]), vec3(&end["axis"]).norm());
            meshes.push(crate::wire::housing(
                at,
                axis,
                Material::plastic(hex_linear("#161616"), 0.55),
            ));
            let top = at + axis * (crate::wire::HOUSING - crate::wire::INSERT);
            ends.push((top, names.get(k).copied().unwrap_or("").to_string(), colour));
        }
        for mesh in &mut meshes[first..] {
            mesh.wire = Some(index);
        }
    }
    for mark in built["solder"].as_array().into_iter().flatten() {
        let points: Vec<V3> = (mark["points"].as_array().into_iter().flatten())
            .map(vec3)
            .collect();
        let size = |key: &str| mark[key].as_f64().unwrap_or(1.0);
        let mut mat = Material::plastic(
            hex_linear(mark["colour"].as_str().unwrap_or("#ffffff")),
            0.4,
        );
        if mark["metal"] == true {
            mat.metallic = 0.7;
        }
        meshes.push(match points[..] {
            [at] => crate::wire::dome(at, size("radius"), size("height"), mat),
            _ => crate::wire::straight(&points, size("radius"), mat),
        });
    }
    let boxes: Vec<Box3> = built["boxes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| Box3 {
            min: vec3(&b["min"]),
            max: vec3(&b["max"]),
        })
        .collect();
    Drawn {
        meshes,
        milky,
        boxes,
        wire_boxes,
        parts,
        top_names,
        ends,
        errors,
    }
}

/// Applies what the build set on an instance's body, as the viewer's `applyBody`, posed as the
/// frame shows it. An error leaves the caller to draw the GLB as it loaded.
fn apply(body: &mut Body, instance: &Value, live: &Frame) -> Result<(), String> {
    let part = instance["part"].as_str().unwrap_or("");
    let model = body.model;
    let named = |name: &str| {
        model
            .node(name)
            .ok_or_else(|| format!("{part}: the GLB has no node \"{name}\""))
    };
    for colour in instance["colours"].as_array().into_iter().flatten() {
        let node = named(colour["node"].as_str().unwrap_or(""))?;
        let c = hex_linear(colour["colour"].as_str().unwrap_or("#ffffff"));
        for key in keys(model, node) {
            if let Some(look) = body.looks.get_mut(&key) {
                look.base = c;
            }
        }
    }
    for glow in instance["glows"].as_array().into_iter().flatten() {
        let node = named(glow["node"].as_str().unwrap_or(""))?;
        let by = &glow["by"];
        let channel = by["channel"].as_i64().unwrap_or(-1);
        for key in keys(model, node) {
            let Some(look) = body.looks.get_mut(&key) else {
                continue;
            };
            let base = look.base;
            let (emissive, intensity, bloom) = if by["kind"] == "pixel" {
                let rgb = usize::try_from(channel)
                    .ok()
                    .and_then(|c| live.frame["pixel_rgb"].get(c));
                let c = |i: usize| {
                    rgb.and_then(|v| v.get(i))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0)
                };
                let (r, g, b) = (c(0), c(1), c(2));
                let peak = r.max(g).max(b);
                if peak > 0.0 {
                    let colour = [
                        srgb_to_linear((r / peak) as f32),
                        srgb_to_linear((g / peak) as f32),
                        srgb_to_linear((b / peak) as f32),
                    ];
                    let intensity = if peak >= 255.0 {
                        1.0
                    } else {
                        crate::math::linear_to_srgb((peak / 255.0) as f32)
                    };
                    // The light the LED gives, its duty, which its halo spreads.
                    let duty = srgb_to_linear(intensity);
                    (colour, intensity, Bloom::Pixel(colour.map(|v| v * duty)))
                } else {
                    ([0.0; 3], 0.0, Bloom::None)
                }
            } else {
                let full = by["full"].as_f64().unwrap_or(1.0);
                let amps = live.number("led_a", channel).unwrap_or(0.0);
                let intensity = if amps > 0.0 && amps.is_finite() {
                    (amps / full) as f32
                } else {
                    0.0
                };
                let bloom = if intensity >= 1.0 {
                    Bloom::Threshold
                } else {
                    Bloom::None
                };
                (glow_colour(base), intensity, bloom)
            };
            body.lit.insert(key, (emissive, intensity));
            look.emissive = emissive.map(|v| v * intensity);
            look.base = base.map(|v| v * UNLIT * (1.0 - intensity).max(0.0));
            look.bloom = bloom;
        }
    }
    for screen in instance["screens"].as_array().into_iter().flatten() {
        let node = named(screen["node"].as_str().unwrap_or(""))?;
        let channel = screen["channel"].as_i64().unwrap_or(-1);
        let glass = usize::try_from(channel)
            .ok()
            .and_then(|c| live.frame["screens"].get(c));
        let image = glass.and_then(|g| {
            let (w, h) = (
                g["width"].as_u64()? as usize,
                g["height"].as_u64()? as usize,
            );
            let bytes = decode_base64(g["rgba"].as_str()?);
            (bytes.len() == w * h * 4).then(|| {
                Arc::new(Image {
                    w,
                    h,
                    px: bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|c| [c[0], c[1], c[2]].map(|v| srgb_to_linear(f32::from(v) / 255.0)))
                        .collect(),
                })
            })
        });
        let light = live
            .number("screen_light", channel)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0) as f32;
        for at in under(model, node) {
            body.glass.insert(at, (image.clone(), light));
            for k in 0..model.tree.nodes[at].primitives.len() {
                if let Some(look) = body.looks.get_mut(&(at, k)) {
                    look.base = [0.0; 3];
                    look.emissive = [0.0; 3];
                }
            }
        }
    }
    if instance["printed"].as_bool() == Some(true) {
        body.printed = true;
        for look in body.looks.values_mut() {
            // A GLB written with no finish loads as bare metal, which draws dark.
            look.metallic = 0.0;
            look.opacity = SEE_THROUGH;
        }
    }
    Ok(())
}

/// Whether `drawn` has a mesh that blooms.
pub(crate) fn blooms(drawn: &Drawn) -> bool {
    drawn.meshes.iter().any(|m| m.mat.bloom != Bloom::None)
}
