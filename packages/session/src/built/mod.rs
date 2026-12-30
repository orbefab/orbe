//! The scene build works out where each part of a scene draws, how its model is coloured, what
//! lights and moves it, and where each jumper runs, once, from the scene's view and the parts'
//! models. The `scene` message carries it, so every viewer draws the same scene, and the
//! viewer's three.js only draws it and handles a person's presses and drags.
//!
//! Positions are in mm. An instance's transform is in its parent's frame, which is the part
//! frame, +Z up. Wires, boxes and wire ends are in the viewer's world, +Y up, where part
//! (x, y, z) lands at world (x, z, -y).

mod diffuse;
mod glb;
mod math;
mod refs;
#[cfg(test)]
mod tests;
mod wire;

use std::collections::{BTreeMap, BTreeSet};

use orbe_scene::{Instance, MountedOn, PartData, Placement, View};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::currents::{Link, LinkKind};
use crate::live::{Channels, LiveParam};
use diffuse::{BuiltDiffuse, Led};
use glb::Model;
pub use glb::Primitive;
use math::{Aabb, M4, V3};
pub(crate) use refs::pins_of;
use refs::{LeadAt, instance_at, lead_ref, leads_of, ref_of};

/// The scene as a viewer draws it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct Built {
    /// Each instance at every depth, each before its own children, in the order the scene and
    /// each part list them.
    pub(crate) instances: Vec<BuiltInstance>,
    /// Each node that slides while a switch is closed, such as a button's plunger.
    pub(crate) slides: Vec<BuiltSlide>,
    /// Each node that slides with a param, such as a slide switch's knob.
    pub(crate) sliders: Vec<BuiltSlider>,
    /// Each node a param or a servo's horn turns, in the order a frame turns them, so two turns
    /// of one node compose.
    pub(crate) turns: Vec<BuiltTurn>,
    /// Each milky body with an LED behind it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) diffuse: Vec<BuiltDiffuse>,
    /// Each jumper the viewer draws.
    pub(crate) wires: Vec<BuiltWire>,
    /// In the viewer's world, one box per top-level instance that draws anything, then one per
    /// wire, for the camera, the lights and the floor.
    pub(crate) boxes: Vec<Bounds>,
    /// One line per instance or wire that could not be drawn as the scene says, each starting
    /// with its ref. The rest of the scene still draws.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) errors: Vec<String>,
    /// What the viewer drew another way than the part data asks, such as a resistance no colour
    /// code shows, one line each.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) warnings: Vec<String>,
}

/// One instance, as its group, which holds its model's body and its children's groups.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct BuiltInstance {
    /// Its path of role names from the scene, joined by dots, such as `nano.r_tx`. Its ref is
    /// `@` and this.
    pub(crate) path: String,
    /// A key of the scene message's `parts`, whose `model` the body draws.
    pub(crate) part: String,
    /// What its group hangs under. Absent at the top of the scene.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) on: Option<Hang>,
    /// The group's transform in the frame of what it hangs under, a 4x4 matrix in column order,
    /// as three's `Matrix4.elements`.
    pub(crate) matrix: [f64; 16],
    /// The part has a press control.
    pub(crate) pressable: bool,
    /// Printed label on a remote key, for the viewer's key list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
    /// Why the part is not simulated, for hover.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) why: Option<String>,
    /// Why its model draws as the GLB has it, with nothing below applied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
    /// The nodes each lead's hover names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) leads: Vec<BuiltLead>,
    /// Colours set on nodes, such as a choice's tint or a resistor's bands, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) colours: Vec<BuiltColour>,
    /// Each node that glows with an LED's light.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) glows: Vec<BuiltGlow>,
    /// Each node that shows a screen's glass.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) screens: Vec<BuiltScreen>,
    /// A printed part checked by its mesh, such as a case, which draws see-through.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) printed: bool,
}

/// Where an instance's group hangs.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct Hang {
    /// The index in `instances` of the instance it hangs under.
    pub(crate) instance: usize,
    /// A node of that instance's body, the node of the joint it sits on. Absent when it hangs
    /// on the group itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) node: Option<String>,
}

/// The ref a lead's nodes show on hover.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct BuiltLead {
    pub(crate) nodes: Vec<String>,
    #[cfg_attr(test, schemars(with = "crate::Ref"))]
    pub(crate) r#ref: String,
    /// Why its net is not simulated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) why: Option<String>,
    /// Where a lead that shares its node with others is, in mm in its part's frame, so hover
    /// finds it in the one mesh they are drawn as. Such a lead names no node here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) at: Option<[f64; 3]>,
}

/// A colour on every mesh under a node, as CSS text such as `#d12b2b`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct BuiltColour {
    pub(crate) node: String,
    pub(crate) colour: String,
}

/// A node that glows, and what lights it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct BuiltGlow {
    pub(crate) node: String,
    pub(crate) by: GlowDrive,
}

/// What lights a glow, an LED's current on its `channels.leds` channel, with `full` the current
/// that is intensity 1, or an addressable LED's colour on its `channels.pixels` channel.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum GlowDrive {
    Current { full: f64, channel: usize },
    Pixel { channel: usize },
}

/// A node that shows the glass of the screen on its `channels.screens` channel.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct BuiltScreen {
    pub(crate) node: String,
    pub(crate) channel: usize,
    /// The touch controller a finger on the glass presses.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, schemars(with = "Option<crate::Ref>"))]
    pub(crate) touch: Option<String>,
}

/// A node that moves by `delta` from where the model draws it while its switch is closed.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct BuiltSlide {
    /// The index in `instances` of the instance whose body holds the node.
    pub(crate) instance: usize,
    pub(crate) node: String,
    /// In the frame of the node's parent.
    #[cfg_attr(test, schemars(schema_with = "vec3"))]
    pub(crate) delta: V3,
    /// Its switch, per `channels.switches`.
    pub(crate) channel: usize,
}

/// A node that slides with a param, between two ends.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct BuiltSlider {
    /// The index in `instances` of the instance whose body holds the node.
    pub(crate) instance: usize,
    pub(crate) node: String,
    /// From the node's place at `min` to its place at `max`, in the frame of its parent. The
    /// model draws it halfway.
    #[cfg_attr(test, schemars(schema_with = "vec3"))]
    pub(crate) delta: V3,
    pub(crate) min: f64,
    pub(crate) max: f64,
    /// The param's index in a frame's `params`, or -1 when none runs it.
    pub(crate) channel: i64,
    /// The value that poses the node when no frame says more, the instance's own.
    pub(crate) value: f64,
}

/// A node that turns with a param or a servo's horn.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct BuiltTurn {
    /// The index in `instances` of the instance whose part has the joint.
    pub(crate) owner: usize,
    /// The index in `instances` of the instance whose body holds the node, the owner or one of
    /// its children.
    pub(crate) instance: usize,
    pub(crate) node: String,
    /// The turn axis in the frame of the node's parent, a unit vector.
    #[cfg_attr(test, schemars(schema_with = "vec3"))]
    pub(crate) axis: V3,
    /// The turn in radians from where the model draws the node is `per` times the value plus
    /// `zero`.
    pub(crate) per: f64,
    pub(crate) zero: f64,
    /// The param's index in a frame's `params`, or the servo's in `horn_deg`. -1 when neither
    /// runs it.
    pub(crate) channel: i64,
    /// The value comes from a frame's `horn_deg`, in degrees, rather than its `params`.
    pub(crate) horn: bool,
    /// The value that poses the node when no frame says more, the instance's own, or 90 for a
    /// horn.
    pub(crate) value: f64,
    /// Radians the node turns for one step of its param, when a drag turns it a step at a time,
    /// as a knob's ring. The param is the scene message's `params` at `sets`, else at `channel`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dial: Option<f64>,
    /// The index in `params` of the param a drag sets, on a turn that follows something else, as
    /// an encoder's shaft follows its angle in `horn_deg`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sets: Option<usize>,
    /// The node goes back to the middle of its param's range when a hand lets go.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) spring: bool,
}

/// A jumper, its route in the viewer's world.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct BuiltWire {
    /// The tube's points, from the housing at one end to the housing at the other.
    #[cfg_attr(test, schemars(schema_with = "vec3s"))]
    pub(crate) points: Vec<V3>,
    /// Each lead's tip the wire plugs onto.
    pub(crate) ends: [WireEnd; 2],
    /// CSS text, the wire's own or the next of the palette.
    pub(crate) colour: String,
    /// The scene's names for its two ends, such as `bb.a12`, in the order of `ends`.
    pub(crate) between: [String; 2],
}

/// A lead's tip and the unit direction the lead points, out of its part.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct WireEnd {
    #[cfg_attr(test, schemars(schema_with = "vec3"))]
    pub(crate) at: V3,
    #[cfg_attr(test, schemars(schema_with = "vec3"))]
    pub(crate) axis: V3,
}

/// An axis-aligned box.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct Bounds {
    #[cfg_attr(test, schemars(schema_with = "vec3"))]
    pub(crate) min: V3,
    #[cfg_attr(test, schemars(schema_with = "vec3"))]
    pub(crate) max: V3,
}

impl Bounds {
    fn of(area: &Aabb) -> Bounds {
        Bounds {
            min: area.min,
            max: area.max,
        }
    }
}

#[cfg(test)]
fn vec3(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({ "$ref": "./view#/$defs/Vec3" })
}

#[cfg(test)]
pub(crate) fn vec3s(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({ "type": "array", "items": { "$ref": "./view#/$defs/Vec3" } })
}

/// The one mapping from the part frame (mm, +Z up) into the viewer's world (mm, +Y up), a turn
/// of -90 degrees about X. Part (x, y, z) lands at world (x, z, -y).
fn to_world() -> M4 {
    M4::euler_zyx([0.0; 3], [-std::f64::consts::FRAC_PI_2, 0.0, 0.0])
}

/// How a placement's transform reads, as the viewer sets a group's position and turn from it.
fn placed(placement: &Placement) -> M4 {
    M4::euler_zyx(placement.at, placement.rotate.map(|deg| deg.to_radians()))
}

/// How far a link's line goes into a part whose middle it does not run to, in mm.
const PIN_MM: f64 = 5.0;

/// The gap between parts laid out in a row, in mm.
const LAYOUT_GAP_MM: f64 = 8.0;

/// A press node, found before the scene is placed.
struct Press {
    instance: usize,
    node: String,
    slide: V3,
    channel: usize,
}

/// A node a param slides, found before the scene is placed.
struct Slider {
    instance: usize,
    node: String,
    slide: V3,
    min: f64,
    max: f64,
    channel: i64,
    value: f64,
}

/// A turn, found before the scene is placed.
struct Turn {
    /// The instance whose group the axis is in.
    owner: usize,
    /// The instance whose body holds the node.
    instance: usize,
    node: String,
    axis: V3,
    per: f64,
    zero: f64,
    channel: i64,
    horn: bool,
    value: f64,
    dial: Option<f64>,
    sets: Option<usize>,
    spring: bool,
}

/// A turn on a child's node, as `"sw/plunger"`, found once the child has drawn its body.
struct ChildTurn {
    /// The child's path, joined by dots.
    at: String,
    name: String,
    /// The composite part's ref, for an error.
    r#ref: String,
    turn: Turn,
}

/// What a body adds when it draws.
#[derive(Default)]
struct Body {
    leads: Vec<BuiltLead>,
    colours: Vec<BuiltColour>,
    glows: Vec<BuiltGlow>,
    screens: Vec<BuiltScreen>,
    presses: Vec<Press>,
    sliders: Vec<Slider>,
    turns: Vec<Turn>,
    child_turns: Vec<ChildTurn>,
    printed: bool,
}

/// One instance while the scene builds.
struct Group<'v> {
    instance: &'v Instance,
    /// Its parent group, by index, and the node of that group's body it hangs on.
    parent: Option<(usize, Option<String>)>,
    /// Its transform in the frame of what it hangs on.
    matrix: M4,
    /// Its model's body, when its part has one that reads.
    model: Option<&'v Model>,
    top: bool,
}

struct Builder<'v> {
    view: &'v View,
    channels: &'v Channels,
    params: &'v [LiveParam],
    models: &'v Models<'v>,
    pin_reasons: BTreeMap<&'v str, &'v str>,
    groups: Vec<Group<'v>>,
    /// Each instance's index in `groups`, by its path joined by dots.
    by_path: BTreeMap<String, usize>,
    out: Vec<BuiltInstance>,
    presses: Vec<Press>,
    sliders: Vec<Slider>,
    turns: Vec<Turn>,
    child_turns: Vec<ChildTurn>,
    errors: Vec<String>,
    warnings: Vec<String>,
}

/// Where a link of [`crate::currents::links`] runs in the scene [`build`] draws.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Course {
    /// Along this one of [`Built::wires`].
    Wire(usize),
    /// Through these points of the viewer's world, from the link's first end to its second. A
    /// line inside a part joins its legs, and is not the path the current takes there.
    Line(Vec<V3>),
    /// The scene does not draw it.
    Hidden,
}

type Models<'v> = BTreeMap<&'v str, Result<Model, String>>;

fn models_of(view: &View) -> Models<'_> {
    (view.models.iter())
        .map(|(url, bytes)| (url.as_str(), glb::read(file_of(url), &bytes.0)))
        .collect()
}

/// The scene `view` draws, with the channels and live params its session's frames follow.
pub(crate) fn build(view: &View, channels: &Channels, params: &[LiveParam]) -> Built {
    Builder::new(view, channels, params, &models_of(view)).run()
}

/// Where each of `links` runs, with every part where [`build`] puts it. It routes no wire.
pub(crate) fn courses(view: &View, channels: &Channels, links: &[Link]) -> Vec<Course> {
    let models = models_of(view);
    let mut builder = Builder::new(view, channels, &[], &models);
    let tops = builder.place();
    builder.courses(&tops, links)
}

/// The text JavaScript's `String(value)` gives a param's value, which keys its tints.
fn js_text(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => js_number(number.as_f64().unwrap_or(f64::NAN)),
        Some(Value::Null) => "null".into(),
        Some(other) => other.to_string(),
    }
}

/// A number as JavaScript writes it, for the plain values a part's params take.
fn js_number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

/// The IEC 60062 colour code's digits, black to white.
const DIGIT: [&str; 10] = [
    "#161616", "#6b3a1f", "#d12b2b", "#ff8a1e", "#f2d21b", "#2f9e44", "#2f5fd0", "#7b3ff0",
    "#8d8d8d", "#f4f4f4",
];
const GOLD: &str = "#d4af37";
const SILVER: &str = "#c0c0c0";

/// The four band colours of a 4-band resistor of `ohms`, rounded to two significant digits as
/// one is, with the gold 5 % tolerance band, or `None` for a value no 4-band code shows,
/// outside 0.1 ohm to 99 Gohm.
pub(crate) fn four_bands(ohms: f64) -> Option<[&'static str; 4]> {
    if !(ohms > 0.0 && ohms.is_finite()) {
        return None;
    }
    let mut exponent = libm::floor(libm::log10(ohms)) - 1.0;
    let mut digits = (ohms / libm::pow(10.0, exponent)).round();
    if digits >= 100.0 {
        exponent += 1.0;
        digits = (digits / 10.0).round();
    } else if digits < 10.0 {
        exponent -= 1.0;
        digits = (ohms / libm::pow(10.0, exponent)).round();
    }
    let multiplier = match exponent {
        -2.0 => SILVER,
        -1.0 => GOLD,
        e if (0.0..=9.0).contains(&e) => DIGIT[e as usize],
        _ => return None,
    };
    let tens = DIGIT.get((digits / 10.0).floor() as usize)?;
    let ones = DIGIT.get((digits % 10.0) as usize)?;
    Some([tens, ones, multiplier, GOLD])
}

/// The path from the project's folder of the model the page loads at `url`.
fn file_of(url: &str) -> &str {
    url.trim_start_matches('/')
}

/// The value `instance` gives `name`, its own param or a child's as `"x.position"`.
fn param_value<'i>(instance: &'i Instance, name: &str) -> Option<&'i Value> {
    match name.split_once('.') {
        None => instance.params.get(name),
        Some((child, rest)) => {
            let child = instance.children.iter().find(|c| c.name == child)?;
            param_value(child, rest)
        }
    }
}

fn index_of(list: &[String], item: &str) -> Option<usize> {
    list.iter().position(|each| each == item)
}

impl<'v> Builder<'v> {
    fn new(
        view: &'v View,
        channels: &'v Channels,
        params: &'v [LiveParam],
        models: &'v Models<'v>,
    ) -> Builder<'v> {
        Builder {
            view,
            channels,
            params,
            models,
            pin_reasons: view
                .not_simulated
                .iter()
                .map(|pin| (pin.r#ref.as_str(), pin.why.as_str()))
                .collect(),
            groups: Vec::new(),
            by_path: BTreeMap::new(),
            out: Vec::new(),
            presses: Vec::new(),
            sliders: Vec::new(),
            turns: Vec::new(),
            child_turns: Vec::new(),
            errors: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn part(&self, instance: &Instance) -> Result<&'v PartData, String> {
        self.view
            .parts
            .get(&instance.part)
            .ok_or_else(|| format!("scene message: no part data for \"{}\"", instance.part))
    }

    /// The model `part` draws, or `Ok(None)` for a part with none.
    fn model(&self, part: &PartData) -> Result<Option<&'v Model>, String> {
        let Some(url) = &part.model else {
            return Ok(None);
        };
        match self.models.get(url.as_str()) {
            None => Err(format!("model {} is not loaded", file_of(url))),
            Some(Err(why)) => Err(why.clone()),
            Some(Ok(model)) => Ok(Some(model)),
        }
    }

    /// What drives a glow `by` names. `"brightness"` is the part's one LED. A segment name is
    /// that body's current, on `channels.leds` as `@disp.seg_a`, using the same `full`. Any
    /// other name is the part's colour reading, and the session sends its colour when the part
    /// is on `channels.pixels`. `None` when the session sends nothing to draw it by.
    fn glow_drive(&self, r#ref: &str, part: &PartData, by: &str) -> Option<GlowDrive> {
        let full = part.readings.brightness.as_ref().map(|b| b.full);
        let leds = &self.channels.leds;
        if by == "brightness" {
            let channel = index_of(leds, r#ref)?;
            return full.map(|full| GlowDrive::Current { full, channel });
        }
        if let (Some(channel), Some(full)) = (index_of(leds, &format!("{ref}.{by}")), full) {
            return Some(GlowDrive::Current { full, channel });
        }
        index_of(&self.channels.pixels, r#ref).map(|channel| GlowDrive::Pixel { channel })
    }

    /// Draws the instance's body. An error leaves nothing of it applied.
    fn draw_body(
        &mut self,
        index: usize,
        instance: &Instance,
        path: &[String],
    ) -> Result<Body, String> {
        let part = self.part(instance)?;
        let r#ref = ref_of(path);
        let Some(model) = self.model(part)? else {
            return Ok(Body::default());
        };
        let named = |node: &str| -> Result<(), String> {
            model
                .node(node)
                .map(|_| ())
                .ok_or_else(|| format!("{}: the GLB has no node \"{node}\"", instance.part))
        };
        let mut body = Body::default();
        // Leads that name one node are one mesh, which hover can't tell apart.
        let mut seen = BTreeSet::new();
        let shared: BTreeSet<&str> = part
            .anchors
            .iter()
            .filter_map(|anchor| anchor["node"].as_str())
            .filter(|node| !seen.insert(*node))
            .collect();
        for anchor in &part.anchors {
            let Some(lead) = anchor["lead"].as_u64() else {
                continue;
            };
            let at = LeadAt {
                path: path.to_vec(),
                lead,
            };
            let Some(hover) = lead_ref(self.view, &at) else {
                continue;
            };
            let also = anchor["also"].as_array().into_iter().flatten();
            let merged = anchor["node"]
                .as_str()
                .is_some_and(|node| shared.contains(node));
            let nodes = anchor["node"]
                .as_str()
                .into_iter()
                .chain(also.filter_map(Value::as_str))
                .filter(|_| !merged)
                .map(String::from)
                .collect();
            let at = merged
                .then(|| <[f64; 3]>::deserialize(&anchor["at"]).ok())
                .flatten();
            let why = self
                .pin_reasons
                .get(hover.as_str())
                .map(|why| why.to_string());
            body.leads.push(BuiltLead {
                nodes,
                r#ref: hover,
                why,
                at,
            });
        }
        let view = &part.view;
        for tint in view["tint"].as_array().into_iter().flatten() {
            let (node, by) = (
                tint["node"].as_str().unwrap_or(""),
                tint["by"].as_str().unwrap_or(""),
            );
            let Some(colour) = part
                .tints
                .get(by)
                .and_then(|tints| tints.get(&js_text(instance.params.get(by))))
            else {
                continue;
            };
            named(node)?;
            body.colours.push(BuiltColour {
                node: node.to_string(),
                colour: colour.clone(),
            });
        }
        for recolour in view["recolour"].as_array().into_iter().flatten() {
            let by = recolour["by"].as_str().unwrap_or("");
            let Some(ohms) = instance.params.get(by).and_then(Value::as_f64) else {
                return Err(format!("param \"{by}\" is not a number"));
            };
            let Some(bands) = four_bands(ohms) else {
                self.warnings.push(format!(
                    "{ref}: no 4-band code for {} ohm, so its bands keep the model's colours",
                    js_number(ohms)
                ));
                continue;
            };
            for (k, node) in recolour["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let node = node.as_str().unwrap_or("");
                named(node)?;
                body.colours.push(BuiltColour {
                    node: node.to_string(),
                    colour: bands.get(k).copied().unwrap_or("#000000").to_string(),
                });
            }
        }
        for glow in view["glow"].as_array().into_iter().flatten() {
            let (node, by) = (
                glow["node"].as_str().unwrap_or(""),
                glow["by"].as_str().unwrap_or(""),
            );
            let Some(drive) = self.glow_drive(&r#ref, part, by) else {
                continue;
            };
            named(node)?;
            body.glows.push(BuiltGlow {
                node: node.to_string(),
                by: drive,
            });
        }
        for screen in view["screen"].as_array().into_iter().flatten() {
            let node = screen["node"].as_str().unwrap_or("");
            let Some(channel) = index_of(&self.channels.screens, &r#ref) else {
                continue;
            };
            named(node)?;
            body.screens.push(BuiltScreen {
                node: node.to_string(),
                channel,
                touch: self.channels.touch.get(channel).cloned().flatten(),
            });
        }
        if let (Some(press), Some(channel)) = (
            &part.controls.press,
            index_of(&self.channels.switches, &r#ref),
        ) {
            let joint = part
                .joints
                .get(&press.joint)
                .ok_or_else(|| format!("controls.press names no joint \"{}\"", press.joint))?;
            let slide = joint.slide.ok_or_else(|| {
                format!(
                    "controls.press names joint \"{}\", which does not slide",
                    press.joint
                )
            })?;
            named(&joint.node)?;
            body.presses.push(Press {
                instance: index,
                node: joint.node.clone(),
                slide: math::scale(slide, joint.range),
                channel,
            });
        }
        for joint in part.joints.values() {
            if let (Some(slide), Some(by)) = (joint.slide, &joint.by) {
                named(&joint.node)?;
                if by.max <= by.min {
                    continue;
                }
                let param = format!("{ref}.{}", by.param);
                let own = param_value(instance, &by.param).and_then(Value::as_f64);
                body.sliders.push(Slider {
                    instance: index,
                    node: joint.node.clone(),
                    slide: math::scale(slide, joint.range),
                    min: by.min,
                    max: by.max,
                    channel: (self.params.iter())
                        .position(|p| p.r#ref == param || p.inner.contains(&param))
                        .map_or(-1, |k| k as i64),
                    value: own.unwrap_or((by.min + by.max) / 2.0),
                });
                continue;
            }
            let (Some(axis), Some(by)) = (joint.turn, &joint.by) else {
                continue;
            };
            let own = param_value(instance, &by.param).and_then(Value::as_f64);
            let radians = joint.range.to_radians();
            let live_param = |name: &str| {
                let param = format!("{ref}.{name}");
                (self.params.iter()).position(|p| p.r#ref == param || p.inner.contains(&param))
            };
            let param_channel = live_param(&by.param);
            let horn_channel = index_of(&self.channels.horns, &r#ref);
            let horn = param_channel.is_none() && horn_channel.is_some();
            let live = param_channel.map(|k| &self.params[k]);
            // A continuous joint on a param counted in whole steps turns with a drag, one step
            // at a time.
            let counted = |live: &LiveParam| {
                let step = live.step.unwrap_or(1.0);
                (joint.continuous && !live.is_bool && step.fract() == 0.0 && step >= 1.0)
                    .then_some(step)
            };
            // An encoder's shaft follows its angle, and a drag sets the count that turns it.
            let hand = joint.hand.as_ref().filter(|_| horn).and_then(|hand| {
                let sets = live_param(&hand.param)?;
                let step = counted(&self.params[sets])?;
                Some((sets, radians * hand.degrees * step))
            });
            let dial = match hand {
                Some((_, step)) => Some(step),
                None => live.and_then(counted).map(|step| radians * step),
            };
            let (per, zero) = if joint.continuous {
                (radians, 0.0)
            } else if by.max > by.min {
                // ((value - min) / (max - min) - 0.5) * radians
                let span = by.max - by.min;
                (radians / span, (-by.min / span - 0.5) * radians)
            } else {
                (0.0, 0.0)
            };
            let channel = if horn { horn_channel } else { param_channel };
            let value = match (joint.continuous, horn, own) {
                (true, false, Some(own)) => own,
                (true, _, _) => 0.0,
                (false, true, _) => 90.0,
                (false, false, Some(own)) => own,
                (false, false, None) => (by.min + by.max) / 2.0,
            };
            let turn = Turn {
                owner: index,
                instance: index,
                node: joint.node.clone(),
                axis,
                per,
                zero,
                channel: channel.map_or(-1, |c| c as i64),
                horn,
                value,
                dial,
                sets: hand.map(|(sets, _)| sets),
                spring: joint.spring,
            };
            // A composite part may turn a child's node, which the child draws after this body.
            match joint.node.split_once('/') {
                Some((child, name)) => {
                    let mut at = path.to_vec();
                    at.push(child.to_string());
                    body.child_turns.push(ChildTurn {
                        at: at.join("."),
                        name: name.to_string(),
                        r#ref: r#ref.clone(),
                        turn,
                    });
                }
                None => {
                    named(&joint.node)?;
                    body.turns.push(turn);
                }
            }
        }
        body.printed = part.fit == Some("mesh");
        Ok(body)
    }

    /// Adds the group of `instance` at `path` and each of its children's, depth first.
    fn add(
        &mut self,
        instance: &'v Instance,
        path: Vec<String>,
        parent: Option<usize>,
        matrix: M4,
    ) {
        let index = self.groups.len();
        let r#ref = ref_of(&path);
        let part = self.part(instance).ok();
        let model = part.and_then(|part| self.model(part).ok().flatten());
        self.by_path.insert(path.join("."), index);
        self.groups.push(Group {
            instance,
            parent: parent.map(|p| (p, None)),
            matrix,
            model,
            top: parent.is_none(),
        });
        let pressable = part.is_some_and(|part| part.controls.press.is_some());
        let label = parent
            .and_then(|p| self.part(self.groups[p].instance).ok())
            .and_then(|p| p.key_labels.get(&instance.name))
            .cloned();
        let mut out = BuiltInstance {
            path: path.join("."),
            part: instance.part.clone(),
            on: parent.map(|instance| Hang {
                instance,
                node: None,
            }),
            matrix: matrix.0,
            pressable,
            label,
            why: instance.not_simulated.clone(),
            error: None,
            leads: Vec::new(),
            colours: Vec::new(),
            glows: Vec::new(),
            screens: Vec::new(),
            printed: false,
        };
        match self.draw_body(index, instance, &path) {
            Ok(body) => {
                out.leads = body.leads;
                out.colours = body.colours;
                out.glows = body.glows;
                out.screens = body.screens;
                out.printed = body.printed;
                self.presses.extend(body.presses);
                self.sliders.extend(body.sliders);
                self.turns.extend(body.turns);
                self.child_turns.extend(body.child_turns);
            }
            Err(why) => {
                self.errors.push(format!("{ref}: {why}"));
                out.pressable = false;
                out.error = Some(why);
                // A model that did not read draws nothing, so its group holds no body.
                if part.is_some_and(|part| self.model(part).is_err()) {
                    self.groups[index].model = None;
                }
            }
        }
        self.out.push(out);
        for child in &instance.children {
            let mut child_path = path.clone();
            child_path.push(child.name.clone());
            let Some(placement) = &child.placement else {
                self.errors.push(format!(
                    "{}: the scene message gives this child no placement",
                    ref_of(&child_path)
                ));
                continue;
            };
            self.add(child, child_path, Some(index), placed(placement));
        }
    }

    /// The transform of group `index` in the scene's part frame, from each group's matrix and
    /// the node each hangs on.
    fn frame(&self, index: usize) -> M4 {
        let group = &self.groups[index];
        match &group.parent {
            None => group.matrix,
            Some((parent, node)) => {
                let above = self.frame(*parent);
                let above = match node {
                    None => above,
                    Some(node) => {
                        let found = self.groups[*parent]
                            .model
                            .and_then(|model| model.node(node))
                            .expect("a group hangs only on a node its parent's body has");
                        above.mul(&found.frame)
                    }
                };
                above.mul(&group.matrix)
            }
        }
    }

    /// Each mesh's box under group `index` and every group below it, leaving out the groups
    /// `skip` names but `index` itself, in the frame where group `index` has transform `at`.
    fn boxes_under(
        &self,
        index: usize,
        at: &M4,
        skip: &dyn Fn(usize) -> bool,
        out: &mut Vec<Aabb>,
    ) {
        if let Some(model) = self.groups[index].model {
            model.boxes(at, out);
        }
        for (child, group) in self.groups.iter().enumerate() {
            let Some((parent, node)) = &group.parent else {
                continue;
            };
            if *parent != index || skip(child) {
                continue;
            }
            let above = match node {
                None => *at,
                Some(node) => {
                    let found = self.groups[index]
                        .model
                        .and_then(|model| model.node(node))
                        .expect("a group hangs only on a node its parent's body has");
                    at.mul(&found.frame)
                }
            };
            self.boxes_under(child, &above.mul(&group.matrix), skip, out);
        }
    }

    /// The box around group `index` and what hangs under it, leaving out the groups `skip`
    /// names, in the frame where it has transform `at`.
    fn box_of(&self, index: usize, at: &M4, skip: &dyn Fn(usize) -> bool) -> Aabb {
        let mut boxes = Vec::new();
        self.boxes_under(index, at, skip, &mut boxes);
        let mut area = Aabb::EMPTY;
        for each in &boxes {
            area.union(each);
        }
        area
    }

    /// Lays out each top-level instance the scene leaves unplaced in a row along +X to the
    /// right of everything placed, centred on y = 0, for drawing only.
    fn lay_out(&mut self, tops: &[usize]) {
        let footprint = |builder: &Self, index: usize| {
            builder.box_of(index, &builder.groups[index].matrix, &|_| false)
        };
        let mut right = f64::NEG_INFINITY;
        let mut unplaced = Vec::new();
        for &index in tops {
            if self.groups[index].instance.placement.is_some() {
                let area = footprint(self, index);
                if !area.is_empty() {
                    right = right.max(area.max[0]);
                }
            } else {
                unplaced.push(index);
            }
        }
        let mut cursor = if right.is_finite() {
            right + LAYOUT_GAP_MM
        } else {
            0.0
        };
        for index in unplaced {
            let area = footprint(self, index);
            let (min_x, max_x, y) = if area.is_empty() {
                (0.0, 0.0, 0.0)
            } else {
                (area.min[0], area.max[0], -(area.min[1] + area.max[1]) / 2.0)
            };
            let x = cursor - min_x;
            cursor += max_x - min_x + LAYOUT_GAP_MM;
            let at = placed(&Placement {
                at: [x, 0.0 + y, 0.0],
                rotate: [0.0; 3],
            });
            self.groups[index].matrix = at;
        }
    }

    /// Whether group `inner` is `outer` or sits under it.
    fn within(&self, mut inner: usize, outer: usize) -> bool {
        loop {
            if inner == outer {
                return true;
            }
            match self.groups[inner].parent {
                Some((parent, _)) => inner = parent,
                None => return false,
            }
        }
    }

    /// Hangs the group of each part the scene mounts under what carries it, the node of the
    /// joint it sits on, else the group of the part it sits on. The node's turn then carries it,
    /// and a part on a part that moves moves too.
    fn hang(&mut self, tops: &[usize]) {
        for &index in tops {
            let Some(mount) = &self.groups[index].instance.mount else {
                continue;
            };
            if let Err(why) = self.hang_one(index, mount) {
                let name = &self.groups[index].instance.name;
                self.errors.push(format!("@{name}: {why}"));
            }
        }
    }

    fn hang_one(&mut self, index: usize, mount: &MountedOn) -> Result<(), String> {
        let on_path: Vec<String> = mount.on.split('.').map(String::from).collect();
        let owner = *self
            .by_path
            .get(&mount.on)
            .ok_or_else(|| format!("the scene has no part {} to mount it on", ref_of(&on_path)))?;
        // The group the node is in, the node, and the node's transform in the owner's frame.
        let (parent, node, relative) = match &mount.joint {
            None => (owner, None, M4::IDENTITY),
            Some(joint) => {
                let node = instance_at(self.view, &on_path)
                    .and_then(|(_, part)| part.joints.get(joint))
                    .map(|joint| joint.node.clone())
                    .ok_or_else(|| format!("{} has no joint \"{joint}\"", ref_of(&on_path)))?;
                let (body, name) = match node.split_once('/') {
                    None => (Some(owner), node.as_str()),
                    Some((child, name)) => (
                        self.by_path.get(&format!("{}.{child}", mount.on)).copied(),
                        name,
                    ),
                };
                let missing = || {
                    format!(
                        "{} drew no node \"{node}\" for its joint \"{joint}\"",
                        ref_of(&on_path)
                    )
                };
                let body = body
                    .filter(|&k| self.out[k].error.is_none())
                    .ok_or_else(missing)?;
                let found = self.groups[body]
                    .model
                    .and_then(|model| model.node(name))
                    .ok_or_else(missing)?;
                // The node's place under the owner, walking up from the node's body to it.
                let mut relative = found.frame;
                let mut at = body;
                while at != owner {
                    let group = &self.groups[at];
                    relative = group.matrix.mul(&relative);
                    match &group.parent {
                        Some((parent, None)) => at = *parent,
                        _ => return Err(missing()),
                    }
                }
                (body, Some(name.to_string()), relative)
            }
        };
        if self.within(parent, index) {
            return Err(format!("it sits on {}, which sits on it", ref_of(&on_path)));
        }
        // The frame is in the owner's frame, so undo the node's own place under the owner, and
        // with it the 1000x scale of a GLB body.
        let local = relative.invert().mul(&placed(&mount.frame));
        let group = &mut self.groups[index];
        group.parent = Some((parent, node.clone()));
        group.matrix = local;
        group.top = true;
        self.out[index].on = Some(Hang {
            instance: parent,
            node,
        });
        Ok(())
    }

    /// Each `view.diffuse` body that has an LED behind it, whatever part the LED is on.
    fn diffused(&mut self) -> Vec<BuiltDiffuse> {
        let mut found = Vec::new();
        for index in 0..self.groups.len() {
            let Ok(part) = self.part(self.groups[index].instance) else {
                continue;
            };
            for entry in part.view["diffuse"].as_array().into_iter().flatten() {
                let node = entry["node"].as_str().unwrap_or("");
                let spread = entry["spread"].as_f64().unwrap_or(0.0);
                match self.triangles(index, part, node) {
                    Ok(triangles) => {
                        let leds = self.leds_from(index);
                        found.extend(diffuse::body(index, node.into(), spread, &triangles, leds));
                    }
                    Err(why) => self
                        .errors
                        .push(format!("@{}: {why}", self.out[index].path)),
                }
            }
        }
        found
    }

    /// The triangles under `node` of group `index`'s body, in the group's frame, or none when the
    /// body draws as its GLB loaded.
    fn triangles(&self, index: usize, part: &PartData, node: &str) -> Result<Vec<[V3; 3]>, String> {
        let model = self.groups[index].model;
        let (Some(model), Some(url), None) = (model, &part.model, &self.out[index].error) else {
            return Ok(Vec::new());
        };
        let found = (model.node(node))
            .ok_or_else(|| format!("{}: the GLB has no node \"{node}\"", self.out[index].part))?;
        let bytes = self.view.models.iter().find(|(at, _)| *at == url);
        let bytes = bytes.map_or(&[][..], |(_, bytes)| &bytes.0);
        let read = glb::read_geometry(file_of(url), bytes)?;
        let mut meshes = Vec::new();
        model.meshes(found.at, found.frame, &mut meshes);
        let corners = |(frame, _, at): &(M4, Aabb, _)| {
            let mesh = &read.primitives[at];
            let point = |&k: &u32| frame.point(mesh.positions[k as usize].map(f64::from));
            mesh.indices.iter().map(point).collect::<Vec<V3>>()
        };
        Ok(meshes
            .iter()
            .flat_map(|mesh| corners(mesh).as_chunks::<3>().0.to_vec())
            .collect())
    }

    /// Each node that glows in the scene, in the frame of group `index`.
    fn leds_from(&self, index: usize) -> impl Iterator<Item = Led> {
        let into = self.frame(index).invert();
        (self.out.iter().enumerate())
            .flat_map(|(at, one)| one.glows.iter().map(move |glow| (at, &glow.node)))
            .filter_map(move |(at, node)| {
                let model = self.groups[at].model?;
                let group = into.mul(&self.frame(at));
                let found = model.node(node)?;
                let mut meshes = Vec::new();
                model.meshes(found.at, group.mul(&found.frame), &mut meshes);
                let mut lens = Aabb::EMPTY;
                for (frame, mesh, _) in &meshes {
                    lens.union(&mesh.transformed(frame));
                }
                (!lens.is_empty()).then(|| Led {
                    instance: at,
                    node: node.clone(),
                    at: math::scale(math::add(lens.min, lens.max), 0.5),
                    axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
                        .map(|axis| group.direction(axis)),
                })
            })
    }

    /// The frame, in the viewer's world, of the parent of the node `node` of group `instance`'s
    /// body, or of that group when the node is not found.
    fn node_parent_world(&self, world: &M4, instance: usize, node: &str) -> Option<M4> {
        let group = world.mul(&self.frame(instance));
        let found = self.groups[instance].model?.node(node)?;
        Some(group.mul(&found.parent))
    }

    /// Adds every part and puts each where it sits. Returns the scene's own instances.
    fn place(&mut self) -> Vec<usize> {
        let view = self.view;
        let mut tops = Vec::new();
        for instance in &view.instances {
            tops.push(self.groups.len());
            let matrix = instance.placement.as_ref().map_or(M4::IDENTITY, placed);
            self.add(instance, vec![instance.name.clone()], None, matrix);
        }
        for child_turn in std::mem::take(&mut self.child_turns) {
            let ChildTurn {
                at,
                name,
                r#ref,
                mut turn,
            } = child_turn;
            let found = self.by_path.get(&at).copied().filter(|&k| {
                self.out[k].error.is_none()
                    && self.groups[k].model.and_then(|m| m.node(&name)).is_some()
            });
            match found {
                None => self.errors.push(format!(
                    "{ref}: the child {at} drew no node \"{name}\" to turn"
                )),
                Some(k) => {
                    turn.instance = k;
                    turn.node = name;
                    self.turns.push(turn);
                }
            }
        }
        self.lay_out(&tops);
        self.hang(&tops);
        tops
    }

    fn run(mut self) -> Built {
        let view = self.view;
        let tops = self.place();
        for &index in &tops {
            self.out[index].matrix = self.groups[index].matrix.0;
        }
        let diffuse = self.diffused();
        let world = to_world();

        // `slide` of `instance`'s part, in the frame of the parent of `node`.
        let moved = |instance: usize, node: &str, slide: V3| {
            let parent = self.node_parent_world(&world, instance, node)?;
            let owner = world.mul(&self.frame(instance));
            let into = parent.invert();
            let from = into.point(owner.point([0.0; 3]));
            Some(math::sub(into.point(owner.point(slide)), from))
        };
        let slides = self
            .presses
            .iter()
            .filter_map(|press| {
                Some(BuiltSlide {
                    instance: press.instance,
                    node: press.node.clone(),
                    delta: moved(press.instance, &press.node, press.slide)?,
                    channel: press.channel,
                })
            })
            .collect();
        let sliders = self
            .sliders
            .iter()
            .filter_map(|slider| {
                Some(BuiltSlider {
                    instance: slider.instance,
                    node: slider.node.clone(),
                    delta: moved(slider.instance, &slider.node, slider.slide)?,
                    min: slider.min,
                    max: slider.max,
                    channel: slider.channel,
                    value: slider.value,
                })
            })
            .collect();
        let turns = self
            .turns
            .iter()
            .filter_map(|turn| {
                let parent = self.node_parent_world(&world, turn.instance, &turn.node)?;
                let owner = world.mul(&self.frame(turn.owner));
                let into = parent.invert();
                let from = into.point(owner.point([0.0; 3]));
                let to = into.point(owner.point(turn.axis));
                Some(BuiltTurn {
                    owner: turn.owner,
                    instance: turn.instance,
                    node: turn.node.clone(),
                    axis: math::normalize(math::sub(to, from)),
                    per: turn.per,
                    zero: turn.zero,
                    channel: turn.channel,
                    horn: turn.horn,
                    value: turn.value,
                    dial: turn.dial,
                    sets: turn.sets,
                    spring: turn.spring,
                })
            })
            .collect();

        // A part hung under another keeps its own box. A wire goes around the box of each mesh,
        // so it may pass between an LED's legs, and it runs through a see-through part.
        let is_top = |k: usize| self.groups[k].top;
        let see_through = |k: usize| self.out[k].printed;
        let mut boxes: Vec<Bounds> = Vec::new();
        let mut solid: Vec<Aabb> = Vec::new();
        for &index in &tops {
            let at = world.mul(&self.frame(index));
            let area = self.box_of(index, &at, &|k| is_top(k));
            if !area.is_empty() {
                boxes.push(Bounds::of(&area));
            }
            if !see_through(index) {
                self.boxes_under(index, &at, &|k| is_top(k) || see_through(k), &mut solid);
            }
        }
        let jumpers = view.wires.iter().filter(|wire| wire.kind == "jumper");
        let mut wires = Vec::new();
        for (index, wire) in jumpers.enumerate() {
            match self.wire_ends(&world, &wire.ends) {
                Ok(ends) => wires.push(BuiltWire {
                    points: Vec::new(),
                    ends,
                    colour: wire
                        .color
                        .clone()
                        .unwrap_or_else(|| orbe_scene::jumper_colour(index).into()),
                    between: wire.ends.clone(),
                }),
                Err(why) => self
                    .errors
                    .push(format!("wire {}: {why}", wire.ends.join(" - "))),
            }
        }
        let ends: Vec<[WireEnd; 2]> = wires.iter().map(|wire| wire.ends).collect();
        for (wire, points) in wires.iter_mut().zip(wire::routes(&ends, &solid)) {
            wire.points = points;
        }
        boxes.extend(wires.iter().map(|wire| wire::wire_box(&wire.points)));
        Built {
            instances: self.out,
            slides,
            sliders,
            turns,
            diffuse,
            wires,
            boxes,
            errors: self.errors,
            warnings: self.warnings,
        }
    }

    fn courses(&self, tops: &[usize], links: &[Link]) -> Vec<Course> {
        let world = to_world();
        let mut drawn = 0..;
        let jumpers: Vec<Option<usize>> = (self.view.wires.iter())
            .filter(|wire| wire.kind == "jumper")
            .map(|wire| (self.wire_ends(&world, &wire.ends).ok()).and_then(|_| drawn.next()))
            .collect();
        let tip = |pin: &str| -> Option<WireEnd> {
            (leads_of(self.view, pin).iter()).find_map(|lead| self.wire_end(&world, lead).ok())
        };
        // The middle of a small part that is one piece, where its legs' lines meet.
        let middle = |name: &str| -> Option<V3> {
            let index = *(tops.iter()).find(|&&k| self.groups[k].instance.name == name)?;
            let instance = self.groups[index].instance;
            let part = self.view.parts.get(&instance.part)?;
            if !instance.children.is_empty() || part.leads.len() > 4 {
                return None;
            }
            let area = self.box_of(index, &world.mul(&self.frame(index)), &|_| false);
            (!area.is_empty()).then(|| [0, 1, 2].map(|k| (area.min[k] + area.max[k]) / 2.0))
        };
        let line = |link: &Link| -> Option<Vec<V3>> {
            let [a, b] = link.ends.each_ref().map(|end| end.trim_start_matches('@'));
            let from = tip(a)?;
            let [x, y, z] = from.at;
            Some(match link.kind {
                LinkKind::Wire => return None,
                LinkKind::Strip => vec![from.at, tip(b)?.at],
                // Up out of the hole, then across to the middle of the part.
                LinkKind::Leg => match middle(b) {
                    Some(to) => vec![from.at, [x, to[1].max(y), z], to],
                    None => vec![from.at, [x, y + PIN_MM, z]],
                },
                LinkKind::Pin => {
                    let into = [0, 1, 2].map(|k| from.at[k] - from.axis[k] * PIN_MM);
                    vec![from.at, into]
                }
            })
        };
        (links.iter())
            .map(|link| match link.jumper {
                Some(k) => jumpers[k].map_or(Course::Hidden, Course::Wire),
                None => line(link).map_or(Course::Hidden, Course::Line),
            })
            .collect()
    }

    /// The pair of lead tips, one at each end, nearest each other. An end on a label may reach
    /// several leads.
    fn wire_ends(&self, world: &M4, ends: &[String; 2]) -> Result<[WireEnd; 2], String> {
        let mut tips: Vec<Vec<WireEnd>> = Vec::new();
        for end in ends {
            let leads = leads_of(self.view, end);
            if leads.is_empty() {
                return Err(format!("\"{end}\" reaches no lead"));
            }
            let mut at = Vec::new();
            for lead in leads {
                at.push(self.wire_end(world, &lead)?);
            }
            tips.push(at);
        }
        let mut best = None;
        let mut nearest = f64::INFINITY;
        for from in &tips[0] {
            for to in &tips[1] {
                let d = math::length(math::sub(from.at, to.at));
                if d < nearest {
                    best = Some([*from, *to]);
                    nearest = d;
                }
            }
        }
        best.ok_or_else(|| "no ends".to_string())
    }

    fn wire_end(&self, world: &M4, lead: &LeadAt) -> Result<WireEnd, String> {
        let missing = || format!("{}: no anchor for lead {}", ref_of(&lead.path), lead.lead);
        let group = *self.by_path.get(&lead.path.join(".")).ok_or_else(missing)?;
        let (_, part) = instance_at(self.view, &lead.path).ok_or_else(missing)?;
        let anchor = part
            .anchors
            .iter()
            .find(|anchor| anchor["lead"].as_u64() == Some(lead.lead))
            .ok_or_else(missing)?;
        let three = |key: &str| -> V3 {
            let mut out = [0.0; 3];
            for (slot, item) in out
                .iter_mut()
                .zip(anchor[key].as_array().into_iter().flatten())
            {
                *slot = item.as_f64().unwrap_or(0.0);
            }
            out
        };
        let frame = world.mul(&self.frame(group));
        Ok(WireEnd {
            at: frame.point(three("at")),
            axis: frame.direction(three("axis")),
        })
    }
}

/// A part's model as a viewer draws it: its nodes as three.js names and nests them, with the
/// mesh each draws, for a drawing that finds the nodes the built scene names.
#[derive(Clone, Debug)]
pub struct ModelTree {
    pub nodes: Vec<TreeNode>,
    /// The nodes the body draws, the root's children. The body is the model scaled from m to
    /// mm, and the root's own turn is dropped.
    pub body: Vec<usize>,
}

/// One node of a [`ModelTree`].
#[derive(Clone, Debug)]
pub struct TreeNode {
    /// Its name as three.js gives it.
    pub name: String,
    /// Its transform in its parent node's frame, column-major as three's `Matrix4.elements`.
    pub local: [f64; 16],
    pub children: Vec<usize>,
    /// Each mesh it draws, as the GLB's mesh index and the primitive's index in that mesh.
    pub primitives: Vec<(usize, usize)>,
}

fn tree_of(model: Model) -> ModelTree {
    ModelTree {
        nodes: model
            .nodes
            .into_iter()
            .map(|node| TreeNode {
                name: node.name,
                local: node.local.0,
                children: node.children,
                primitives: node.primitives,
            })
            .collect(),
        body: model.body,
    }
}

/// A part's model with the geometry a drawing needs: its [`ModelTree`], each mesh its nodes
/// draw, and the GLB's materials as its JSON writes them.
#[derive(Clone, Debug)]
pub struct ModelGeometry {
    pub tree: ModelTree,
    /// Each drawn mesh by the GLB's mesh index and the primitive's index in that mesh, as
    /// [`TreeNode::primitives`] names them.
    pub primitives: BTreeMap<(usize, usize), Primitive>,
    pub materials: Vec<Value>,
}

/// Reads `bytes` as a part's model, as the scene build reads it, with the geometry of each mesh
/// the nodes draw, or says why it cannot. It reads only those meshes, checks every offset and stride against the
/// data before it reads, and refuses a model whose drawn meshes hold too many values.
pub fn model_geometry(bytes: &[u8]) -> Result<ModelGeometry, String> {
    let read = glb::read_geometry("model", bytes)?;
    Ok(ModelGeometry {
        tree: tree_of(read.model),
        primitives: read.primitives,
        materials: read.materials,
    })
}

/// How far the model `file`, whose bytes are `bytes`, reaches in the part's x, y and z, in mm,
/// its leads included, or why it cannot be drawn.
pub fn model_size(file: &str, bytes: &[u8]) -> Result<[f64; 3], String> {
    let model = glb::read(file, bytes)?;
    let mut boxes = Vec::new();
    model.boxes(&M4::IDENTITY, &mut boxes);
    let mut whole = Aabb::EMPTY;
    for one in &boxes {
        whole.union(one);
    }
    if whole.is_empty() {
        return Err(format!("{file}: it draws no mesh"));
    }
    Ok([0, 1, 2].map(|axis| whole.max[axis] - whole.min[axis]))
}
