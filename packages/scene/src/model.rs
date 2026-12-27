//! The files' model: what a scene or a part file says, decoded from the syntax tree. Each
//! decoder reports what one file alone can show, and keeps going after a finding.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use orbe_engine::diagnostic::{Group, Subject};
use orbe_engine::netlist::{MIN_GAP_PS, engine_kinds, pair_limits};
use orbe_engine::world::Quantity;

use crate::diagnostic::{Code, Findings, Reported};
use crate::mechanics::{self, Mechanics, Mount};
use crate::name::{NameKind, PARAM_RESERVED, and_list, did_you_mean, problem};
use crate::params::{Cover, Step, cover, dotted, pointer_of, step, tokens, within};
use crate::preview;
use crate::shape::{self, ParamShape, schema, unknown_key};
use crate::source::{FileId, Sources, Span};
use crate::syntax::{Json, Node, Prop};
use crate::units::{self, Unit};

const SCENE_KEYS: &[&str] = &[
    "format", "$schema", "parts", "wires", "layout", "ground", "nets", "sim", "world", "network",
];
/// Part `format` values this binary reads. A format names the shape of a part file, and every
/// value here names the same one. Before a format named shape only, a format rose with each new
/// key, so files from then carry any of these numbers, and this binary reads them alike. A
/// format rises only for a change of shape an older orbe cannot skip, such as a key whose type
/// changes. A new engine kind, key or unit keeps it, and a record needs the orbe of the release
/// that publishes it.
pub const PART_FORMATS: &[u32] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];
/// Scene `format` values this binary reads, each the same shape, as with [`PART_FORMATS`].
pub const SCENE_FORMATS: &[u32] = &[1, 2, 3, 4];

/// What [`PART_FORMATS`] and [`SCENE_FORMATS`] mean, as Markdown. docs/registry.md's "Part
/// formats" holds this text, and a test checks it is the generated one.
pub fn formats_doc() -> String {
    let span = |formats: &[u32]| {
        let first = formats.first().expect("a binary reads a format");
        let last = formats.last().expect("a binary reads a format");
        (format!("{first} to {last}"), *last)
    };
    let (parts, part) = span(PART_FORMATS);
    let (scenes, scene) = span(SCENE_FORMATS);
    format!(
        "A `format` names the shape of a file. This orbe reads part formats {parts} and scene formats {scenes}. \
Within each list every number names the same shape, the one this page and [decisions.md](decisions.md) describe. \
Before a format named shape only, it rose with each new key, so files from then carry any of those numbers, and orbe reads them alike. \
A new part file says {part}, and a new scene says {scene}.\n\n\
A format rises only when a file's shape changes in a way an older orbe cannot skip, such as a key whose type changes or an object built another way. \
A new engine kind, key or unit keeps the format. \
A record needs the orbe of the release that publishes it, as [Versions](#versions) says.\n"
    )
}

/// Screen kinds a part file may name, and that a reading `"of": "screen"` reads.
/// The engine draws a glass for other kinds too, and a part that names one of those
/// is refused until the kind is added here, except in a build with the preview gate open.
const SCREEN_KINDS: &[&str] = &[
    "ssd1306",
    "sh1106",
    "hd44780_i2c",
    "hd44780",
    "max7219",
    "st77916",
    "st7789",
];
/// The engine kinds whose glass carries readable character lines and a backlight.
const TEXT_KINDS: [&str; 2] = ["hd44780_i2c", "hd44780"];
const WIRE_KINDS: &[&str] = &["jumper", "trace", "contact", "under", "bridge"];
/// Meter, the longest wire a hint may give.
const MAX_WIRE_M: f64 = 10.0;
/// A live session's stop, investigation 1's 2-hour cap.
pub const STOP_PS: u64 = 7_200 * 1_000_000_000_000;
const DEFAULT_MAX_STEP_PS: u64 = 10_000_000_000;

/// A pin ref as written, without a leading `@`, split at its dots.
#[derive(Clone, Debug)]
pub(crate) struct Ref {
    pub(crate) text: String,
    pub(crate) segs: Vec<String>,
    pub(crate) span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TypeRef {
    /// `parts/<id>/` in the project.
    Id(String),
    /// Relative to the file that names it.
    Path(String),
}

pub(crate) struct Instance {
    pub(crate) name: String,
    pub(crate) name_span: Span,
    /// `None` when the type is missing or malformed, which is already reported.
    pub(crate) ty: Option<(TypeRef, Span)>,
    pub(crate) params: Vec<Prop>,
    pub(crate) not_simulated: Option<String>,
    /// Each warning the scene accepts on this part, as a build choice.
    pub(crate) accept: Vec<Accept>,
    /// Where `accept` is, when the instance has one.
    pub(crate) accept_span: Option<Span>,
    /// The holes of a solder board whose copper is cut, each with where the scene names it.
    pub(crate) cuts: Vec<(String, Span)>,
}

/// The param a child's value passes down, when it is `{ "param": "<name>" }`.
pub(crate) fn passed(value: &Node) -> Option<&str> {
    value
        .props()
        .filter(|p| p.len() == 1 && p[0].key == "param")
        .and_then(|p| p[0].value.str())
}

pub(crate) struct Wire {
    pub(crate) ends: [Ref; 2],
    pub(crate) span: Span,
    /// Its kind from the hint, `jumper` when the hint names none.
    pub(crate) kind: &'static str,
    /// Meter, the length its hint gives, for the edge check's wiring allowance.
    pub(crate) length: Option<f64>,
}

/// What a scene and a part share.
#[derive(Default)]
pub(crate) struct Comp {
    pub(crate) parts: Vec<Instance>,
    pub(crate) wires: Vec<Wire>,
    pub(crate) ground: Option<Ref>,
}

pub(crate) enum PinDef {
    Leads,
    /// A pin defined by child pins.
    Label(Vec<Ref>),
}

pub(crate) struct Pin {
    pub(crate) name: String,
    pub(crate) def: PinDef,
}

/// One engine part of a part's model.
pub(crate) struct Body {
    /// `None` for a model with one engine part, else its name in the model map.
    pub(crate) name: Option<String>,
    pub(crate) kind: String,
    /// Each engine pin, in the kind's order, with the part pin it sits on.
    pub(crate) pins: Vec<(&'static str, String)>,
}

pub(crate) enum ParamKind {
    Number {
        unit: Unit,
        range: Range,
    },
    Bool,
    Choice(Vec<(String, Vec<(String, Node)>)>),
    File(FileAs),
    /// No `sets`: a part with children hands it to a child with `{ "param": "<name>" }`.
    Through,
}

/// How a file param reads its file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileAs {
    /// UTF-8 text, written into the model as a string.
    Text,
    /// Bytes, written into the model as `{ "sha256", "bytes" }` and kept for the engine.
    Blob,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Range {
    pub(crate) min: Option<f64>,
    pub(crate) max: Option<f64>,
    pub(crate) above: Option<f64>,
    pub(crate) below: Option<f64>,
    pub(crate) step: Option<f64>,
}

impl Range {
    pub(crate) fn has_lower(self) -> bool {
        self.min.is_some() || self.above.is_some()
    }

    pub(crate) fn has_upper(self) -> bool {
        self.max.is_some() || self.below.is_some()
    }

    pub(crate) fn lower(self) -> Option<f64> {
        self.min.or(self.above)
    }

    pub(crate) fn upper(self) -> Option<f64> {
        self.max.or(self.below)
    }
}

pub(crate) struct ParamDecl {
    pub(crate) name: String,
    /// The param's key in the part file.
    pub(crate) span: Span,
    pub(crate) kind: ParamKind,
    /// `None` when the param is required.
    pub(crate) default: Option<Node>,
    /// The part file's own check refused `default`, so instances do not report it again.
    pub(crate) default_refused: bool,
    pub(crate) sets: Option<String>,
    /// The part file's own check refused a pointer of this param, so its values never land.
    pub(crate) sets_refused: bool,
    /// The object a null turns off, such as `/bounce`, on a param whose default turns it on:
    /// the first object on the way of `sets` that `model` writes null. `None` while another
    /// param with "default": null leaves that object off.
    pub(crate) turns_off: Option<String>,
    /// `"live": true`, at that key: a session's `set` changes the param while time runs.
    pub(crate) live: Option<Span>,
}

impl ParamDecl {
    /// Every pointer into `model` this param can set.
    pub(crate) fn pointers(&self) -> Vec<&str> {
        let mut pointers = Vec::new();
        for (pointer, _) in self.writes() {
            if !pointers.contains(&pointer) {
                pointers.push(pointer);
            }
        }
        pointers
    }

    /// Every pointer into `model` this param can set, with the value a choice writes there.
    fn writes(&self) -> Vec<(&str, Option<&Node>)> {
        match &self.kind {
            ParamKind::Choice(choices) => choices
                .iter()
                .flat_map(|(_, sets)| sets.iter().map(|(p, v)| (p.as_str(), Some(v))))
                .collect(),
            _ => self
                .sets
                .as_deref()
                .map(|p| (p, None))
                .into_iter()
                .collect(),
        }
    }

    /// Whether a value of this param turns on the objects its pointer passes through: a param
    /// whose default is null, off until it gets a value, or one that sets a field inside an
    /// object `model` writes null.
    pub(crate) fn opens(&self) -> bool {
        self.off_by_default() || self.turns_off.is_some()
    }

    /// Whether the param's default is null, so it is off until it gets a value.
    pub(crate) fn off_by_default(&self) -> bool {
        self.default.as_ref().is_some_and(Node::is_null)
    }

    /// Whether this param writes an object or a list at `at`, or null to turn it off, so other
    /// params may write the fields inside it: a choice that writes nothing else there, or a
    /// param that turns on what it writes.
    fn holds_object(&self, at: &str) -> bool {
        match &self.kind {
            ParamKind::Choice(_) => {
                self.writes()
                    .into_iter()
                    .filter(|(p, _)| *p == at)
                    .all(|(_, v)| {
                        v.is_some_and(|v| v.is_null() || v.props().is_some() || v.items().is_some())
                    })
            }
            _ => self.opens(),
        }
    }
}

/// A part whose pins are holes a leg plugs into, such as a breadboard's.
pub(crate) struct Holes {
    /// How far a leg goes in, in mm.
    pub(crate) depth: f64,
    /// Each strip's holes, the pins one clip joins.
    pub(crate) strips: Vec<Vec<String>>,
    /// Farad each strip a net reaches adds to the edge check's wiring allowance.
    pub(crate) wiring: f64,
    /// Legs go through the board and are soldered to copper below, as on a hole board or a
    /// printed circuit board. Any number of wires may end on one joint.
    pub(crate) solder: bool,
    /// What the board's design calls a pad, such as `K` for `D1_1`, when its file says.
    pub(crate) functions: BTreeMap<String, String>,
}

/// One warning accepted on one pin, part or quantity, with a reason: on a composite part, a
/// warning about its own design on a child's pin; on a scene's part, a build choice.
#[derive(Clone, Debug)]
pub(crate) struct Accept {
    pub(crate) warning: String,
    /// The rule of the warning it accepts, for a warning that checks several.
    pub(crate) rule: Option<String>,
    /// The pin, part or quantity, from the part that holds the entry.
    pub(crate) pin: Ref,
    pub(crate) why: String,
    /// `up_to` in SI, with its text: a reading past it is not accepted.
    pub(crate) up_to: Option<(f64, String)>,
    pub(crate) span: Span,
}

/// A joint of a composite part that follows a child's param, as `"by": "x.position"`. The
/// loader checks the param once it has read the child.
pub(crate) struct ChildJoint {
    pub(crate) joint: String,
    pub(crate) child: String,
    pub(crate) param: String,
    /// A continuous joint's param needs no bounds.
    pub(crate) continuous: bool,
    /// A joint that springs back needs a live param, which a hand moves.
    pub(crate) spring: bool,
    pub(crate) span: Span,
}

pub(crate) struct Part {
    pub(crate) file: FileId,
    /// The id, or the path a scene names it by, for messages.
    pub(crate) label: String,
    pub(crate) comp: Comp,
    pub(crate) pins: Vec<Pin>,
    pub(crate) model: Option<Node>,
    pub(crate) bodies: Vec<Body>,
    pub(crate) params: Vec<ParamDecl>,
    /// Each `not_simulated` entry's reason with the pins it lists.
    pub(crate) not_simulated: Vec<(String, Vec<String>)>,
    /// Warnings accepted by design on one pin of a child part.
    pub(crate) accept: Vec<Accept>,
    /// What a maker does about each margin warning this part gives, from `margin`.
    pub(crate) margin: Vec<Margin>,
    /// Each joint that follows a child's param.
    pub(crate) child_joints: Vec<ChildJoint>,
    pub(crate) joins_only: bool,
    /// Pins the design leaves open. `net.floating` leaves a net of one out while nothing
    /// outside this part reaches it.
    pub(crate) open: Vec<String>,
    pub(crate) holes: Option<Holes>,
    /// A finding in this part file, which the engine's findings on the part may repeat.
    pub(crate) reported: Option<Reported>,
    /// The oldest orbe that runs this part, when the part file names one.
    pub(crate) orbe: Option<String>,
    /// The connector this part mates with, when it is one.
    pub(crate) mate: Option<MateDecl>,
    pub(crate) mech: Mechanics,
}

/// A plug or a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MateAs {
    Plug,
    Socket,
}

impl MateAs {
    pub(crate) fn word(self) -> &'static str {
        match self {
            MateAs::Plug => "plug",
            MateAs::Socket => "socket",
        }
    }
}

/// A part's `mate`: the connector it is, and its mate frame in the part's frame. The frame's
/// +Z points out of the mating face, the way the other half comes in.
pub(crate) struct MateDecl {
    /// The connector, such as `usb-mini-b`. A plug mates a socket of the same kind.
    pub(crate) kind: String,
    pub(crate) as_: MateAs,
    pub(crate) at: [f64; 3],
    pub(crate) rotate: [f64; 3],
    /// A socket's usual plug, as a part id, which hints name.
    pub(crate) plug: Option<String>,
}

impl Part {
    /// The id the part's model and anchors files are named by, and whether those files are
    /// only beside the part file. A part read by id is named by that id, and a store may hold
    /// its files. A part read by path is named by its file's `part`.
    pub(crate) fn model_id(&self) -> (&str, bool) {
        match &self.mech.model {
            Some(id) => (id, true),
            None => (&self.label, false),
        }
    }

    pub(crate) fn pin(&self, name: &str) -> Option<&Pin> {
        self.pins.iter().find(|p| p.name == name)
    }

    pub(crate) fn param(&self, name: &str) -> Option<&ParamDecl> {
        self.params.iter().find(|p| p.name == name)
    }

    /// The param that turns on the object at `off`, such as `/bounce`: one that opens it and
    /// sets a field inside it, else one that writes the object, or an object or a list
    /// around it.
    pub(crate) fn opener(&self, off: &str) -> Option<&ParamDecl> {
        let inside = |p: &str| p != off && within(p, off);
        self.params
            .iter()
            .find(|d| d.opens() && d.pointers().into_iter().any(inside))
            .or_else(|| {
                self.params.iter().find(|d| {
                    d.writes().into_iter().any(|(p, value)| {
                        within(off, p)
                            && value.is_none_or(|v| v.props().is_some() || v.items().is_some())
                    })
                })
            })
    }

    pub(crate) fn pin_list(&self) -> String {
        self.pins
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// A layout entry's `mate`: the part's connector goes into the connector of the part it names,
/// such as `"usb": { "mate": "nano.usb" }`.
pub(crate) struct Mate {
    /// The scene instance mated.
    pub(crate) name: String,
    /// The part it mates with, as an instance path.
    pub(crate) target: Ref,
}

/// A layout entry's `on`: one pin's leg goes into a hole, such as `"on": { "anode": "bb.f20" }`.
pub(crate) struct Plug {
    /// The scene instance plugged in.
    pub(crate) name: String,
    /// The `on` object, where a finding about the whole plug points.
    pub(crate) span: Span,
    pub(crate) pin: String,
    pub(crate) pin_span: Span,
    /// The hole, as a board's name and a hole pin.
    pub(crate) hole: Ref,
    /// The turn about Z, in degrees.
    pub(crate) turn: f64,
    /// Its legs go into female headers soldered in those holes, so it comes out again.
    pub(crate) sockets: bool,
    /// How the part meets a footprint's pads. `None` when `on` names one hole.
    pub(crate) pads: Option<Pads>,
}

/// How a part's leads meet the pads of a footprint.
pub(crate) enum Pads {
    /// `"on": "pcb.R1"`: lead 1 to pad `R1_1`, lead 2 to `R1_2`.
    Numbers,
    /// `"on": { "anode": "pcb.D1_2", "cathode": "pcb.D1_1" }`: each pin to the pad it names.
    Named(Vec<(String, Span, Ref)>),
}

pub(crate) struct Scene {
    pub(crate) file: FileId,
    /// The scene's root object, where a finding about the whole scene points.
    pub(crate) span: Span,
    pub(crate) comp: Comp,
    pub(crate) plugs: Vec<Plug>,
    pub(crate) mates: Vec<Mate>,
    pub(crate) mounts: Vec<Mount>,
    pub(crate) nets: Vec<(String, Span, Ref)>,
    pub(crate) seed: u64,
    pub(crate) max_step_ps: u64,
    /// Each world quantity the scene sets, in the order it sets them.
    pub(crate) world: Vec<Ambient>,
    /// The room's Wi-Fi, when the scene has one.
    pub(crate) network: Option<crate::network::Network>,
}

/// A world quantity the scene sets: its value at t = 0, then each step's time and value.
pub(crate) struct Ambient {
    pub(crate) quantity: Quantity,
    pub(crate) initial: f64,
    pub(crate) steps: Vec<(u64, f64)>,
}

impl Scene {
    pub(crate) const STOP_PS: u64 = STOP_PS;
}

/// Checks `format` against `formats`, the list the file's kind reads, and gives it. A file in
/// another format is not read further. `part` is the part's label when the file is a part; a
/// scene passes `None` and keeps [`Code::Format`].
fn format_ok(
    file: FileId,
    root: &Node,
    out: &mut Findings,
    formats: &[u32],
    part: Option<&str>,
    add: &str,
) -> bool {
    let reads = formats
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let Some(node) = root.get("format") else {
        let newest = formats.iter().copied().max().unwrap_or(1);
        report_format(
            out,
            part,
            Span::start_of(file),
            "the file has no `format`".into(),
            format!("add \"format\": {newest}; this binary reads format {reads}"),
        );
        return false;
    };
    if whole_format(node).is_some_and(|n| formats.contains(&n)) {
        return true;
    }
    let (message, hint) = format_refusal(node, formats, part, &reads, add);
    report_format(out, part, node.span, message, hint);
    false
}

fn report_format(
    out: &mut Findings,
    part: Option<&str>,
    span: Span,
    message: String,
    hint: String,
) {
    let code = if part.is_some() {
        Code::PartFormat
    } else {
        Code::Format
    };
    out.push(code, span, message, hint);
}

/// What to say when `format` is present and not one `formats` lists. A whole number below
/// the oldest is an older orbe, and one above the newest is a newer orbe. Anything else, a
/// gap included, stays the plain refusal.
///
/// A label that is not an id was opened by path. That file is the user's. `orbe add` writes
/// `parts/<id>/`, so it would replace a catalog copy, or fail `unknown_part`, and leave this
/// file at the old format. The hint tells them to update the file, or to point the scene at
/// the catalog part when the file is a copy of one. A catalog id is named in the `orbe add`
/// the other hints print, so the folder and the quoting match.
fn format_refusal(
    node: &Node,
    formats: &[u32],
    part: Option<&str>,
    reads: &str,
    add: &str,
) -> (String, String) {
    let plain = (
        format!("format {} is not one this binary reads", node.to_value()),
        format!("this binary reads format {reads}"),
    );
    let Some(n) = whole_format(node) else {
        return plain;
    };
    let Some((min, max)) = format_bounds(formats) else {
        return plain;
    };
    if n < min {
        let Some(label) = part else {
            return (
                format!("format {n} is written for an older orbe"),
                format!("this binary reads format {reads}"),
            );
        };
        let message = format!("{label} is written for an older orbe");
        let hint = if is_id(label) {
            let command =
                crate::project::add_writing(add, &[label.to_string()]).expect("the id is named");
            format!("the copy is this project's file. remove the folder and run `{command}`")
        } else {
            format!(
                "update this file to format {max}, including its model. if it copies a catalog part, point the scene at that id instead of this path"
            )
        };
        return (message, hint);
    }
    if n > max {
        return (
            format!("format {n} is newer than this binary reads; this project needs a newer orbe"),
            format!("this binary reads format {reads}"),
        );
    }
    plain
}

fn format_bounds(formats: &[u32]) -> Option<(u32, u32)> {
    Some((
        formats.iter().copied().min()?,
        formats.iter().copied().max()?,
    ))
}

fn whole_format(node: &Node) -> Option<u32> {
    let n = node.number()?;
    if n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= f64::from(u32::MAX) {
        Some(n as u32)
    } else {
        None
    }
}

pub(crate) fn name_ok(
    name: &str,
    span: Span,
    kind: NameKind,
    what: &str,
    out: &mut Findings,
) -> bool {
    match problem(name, kind) {
        None => true,
        Some(reason) => {
            out.push(
                Code::Name,
                span,
                format!("{what} `{name}` {reason}"),
                crate::name::hint(name, &reason),
            );
            false
        }
    }
}

pub(crate) fn decode_scene(
    sources: &Sources,
    file: FileId,
    root: &Node,
    out: &mut Findings,
) -> Option<Scene> {
    let Some(props) = root.props() else {
        schema(out, root, "an object");
        return None;
    };
    if !format_ok(file, root, out, SCENE_FORMATS, None, "") {
        return None;
    }
    let mut scene = Scene {
        file,
        span: root.span,
        comp: Comp::default(),
        plugs: Vec::new(),
        mates: Vec::new(),
        mounts: Vec::new(),
        nets: Vec::new(),
        seed: 0,
        max_step_ps: DEFAULT_MAX_STEP_PS,
        world: Vec::new(),
        network: None,
    };
    for prop in props {
        let value = &prop.value;
        match prop.key.as_str() {
            "format" | "$schema" | "layout" => {}
            "network" => scene.network = crate::network::decode(value, out),
            "parts" => scene.comp.parts = decode_instances(value, out),
            "wires" => scene.comp.wires = decode_wires(sources, value, out),
            "ground" => scene.comp.ground = decode_ref(value, out),
            "nets" => scene.nets = decode_nets(value, out),
            "sim" => decode_sim(value, &mut scene, out),
            "world" => scene.world = decode_world(value, out),
            key if shape::PART.iter().any(|(k, _)| *k == key) => out.push(
                Code::Role,
                prop.key_span,
                format!("a scene has no `{key}`; it is a part's key, and this file is read as a scene"),
                "a part file is used from a scene, as \"btn1\": { \"type\": \"./parts/my-part.jsonc\" }".into(),),
            _ => unknown_key(out, prop, SCENE_KEYS, "a scene"),
        }
    }
    if let Some(layout) = root.get("layout") {
        (scene.plugs, scene.mates, scene.mounts) = decode_layout(layout, &scene.comp, true, out);
    }
    Some(scene)
}

pub(crate) fn decode_part(
    sources: &Sources,
    file: FileId,
    label: String,
    root: &Node,
    out: &mut Findings,
    add: &str,
) -> Option<Part> {
    let renamed = published_accept(root);
    let root = renamed.as_ref().unwrap_or(root);
    let Some(props) = root.props() else {
        schema(out, root, "an object");
        return None;
    };
    if !format_ok(file, root, out, PART_FORMATS, Some(&label), add) {
        return None;
    }
    let mut part = Part {
        file,
        label,
        comp: Comp::default(),
        pins: Vec::new(),
        model: None,
        bodies: Vec::new(),
        params: Vec::new(),
        not_simulated: Vec::new(),
        accept: Vec::new(),
        margin: Vec::new(),
        child_joints: Vec::new(),
        joins_only: false,
        open: Vec::new(),
        holes: None,
        reported: None,
        orbe: None,
        mate: None,
        mech: Mechanics::default(),
    };
    for prop in props {
        let value = &prop.value;
        if preview::OPEN
            && let Some((_, value_shape)) = mechanics::PART.iter().find(|(k, _)| *k == prop.key)
        {
            shape::check(value, value_shape, Some(&prop.key), out);
            mechanics::decode(prop, &mut part.mech, out);
            continue;
        }
        let Some((_, value_shape)) = shape::PART.iter().find(|(k, _)| *k == prop.key) else {
            match prop.key.as_str() {
                key @ ("sim" | "nets" | "world" | "network") => out.push(
                    Code::Role,
                    prop.key_span,
                    format!("a part has no `{key}`; only a scene does"),
                    format!("move `{key}` to the scene that uses this part"),
                ),
                _ => unknown_key(out, prop, &shape::keys(shape::PART), "a part"),
            }
            continue;
        };
        shape::check(value, value_shape, Some(&prop.key), out);
        match prop.key.as_str() {
            "parts" => part.comp.parts = decode_instances(value, out),
            "uses" => refuse_registry_uses(value, out),
            "wires" => part.comp.wires = decode_wires(sources, value, out),
            "ground" => part.comp.ground = decode_ref(value, out),
            "pins" => part.pins = decode_pins(value, out),
            "model" => part.model = Some(value.clone()),
            "readings" => {
                decode_reading_names(value, out);
            }
            "not_simulated" => part.not_simulated = decode_not_simulated(value, out),
            "accept" => part.accept = decode_accept(value, false, out),
            "margin" => part.margin = decode_margin(value, out),
            "buy" => crate::buy::check(value, out),
            "joins_only" => part.joins_only = matches!(value.json, Json::Bool(true)),
            "open" => {
                if value.items().is_some() {
                    part.open = decode_open(value, out);
                }
            }
            "holes" => part.holes = Some(decode_holes(value)),
            "mate" => part.mate = decode_mate_decl(value, out),
            "orbe" => match value.str().and_then(crate::Version::parse) {
                Some(version) => part.orbe = Some(version.to_string()),
                None => out.push(
                    Code::Syntax,
                    value.span,
                    "`orbe` is a version of three numbers, such as 0.2.0",
                    "write the oldest orbe that runs this part, such as \"orbe\": \"0.2.0\"".into(),
                ),
            },
            _ => {}
        }
    }
    if let Some(readings) = root.get("readings") {
        check_rgb_kind(readings, part.model.as_ref(), out);
        check_angle_kind(readings, part.model.as_ref(), out);
        check_screen_kind(readings, part.model.as_ref(), out);
        check_text_and_backlight_kind(
            readings,
            part.model.as_ref(),
            !part.comp.parts.is_empty(),
            out,
        );
    }
    if let Some(params) = root.get("params") {
        part.params = decode_params(params, &part, out);
    }
    if let Some(model) = part.model.clone() {
        part.bodies = decode_bodies(&model, &part, out);
        if !sources.test_kinds {
            refuse_test_kinds(&model, out);
        }
        check_sets(&mut part, &model, out);
    }
    check_live(&part, out);
    if let Some(joints) = root.get("joints") {
        part.child_joints = check_joints(joints, &part, out);
    }
    if let Some(layout) = root.get("layout") {
        decode_layout(layout, &part.comp, false, out);
    }
    check_own_names(root, out);
    if preview::OPEN {
        mechanics::check_names(root, &part.mech, out);
    }
    if let (Some(holes), Some(node)) = (&part.holes, root.get("holes")) {
        check_holes(holes, node, &part, out);
    }
    if let Some(node) = root.get("marks") {
        check_marks(node, &part, out);
    }
    if let Some(node) = root.get("load")
        && node.props().is_some()
        && (node.get("fqbn").is_none() || node.get("arduino_ide").is_none())
    {
        out.push(
            Code::Syntax,
            node.span,
            "`load` needs `fqbn` and `arduino_ide`, the board as arduino-cli and the Arduino IDE name it",
            "write \"load\": { \"fqbn\": \"arduino:avr:nano\", \"arduino_ide\": \"Arduino Nano\" }".into(),
        );
    }
    if let Some(node) = root
        .get("model")
        .and_then(|model| model.get("pin_capacitance"))
    {
        check_pin_capacitance(node, out);
    }
    for (_, pins) in &part.not_simulated {
        for pin in pins {
            if part.pin(pin).is_none() {
                let span = root.get("not_simulated").map_or(root.span, |n| n.span);
                out.push(
                    Code::UnknownPin,
                    span,
                    format!("`not_simulated` lists `{pin}`, which is not a pin of this part"),
                    format!("its pins: {}", part.pin_list()),
                );
            }
        }
    }
    if let Some(node) = root.get("accept")
        && part.comp.parts.is_empty()
        && !part.accept.is_empty()
    {
        out.push(
            Code::Syntax,
            node.span,
            "`accept` is only for a composite part with `parts`",
            "remove `accept` from a leaf part; a scene accepts a build choice on the part it places".into(),
        );
    }
    for child in &part.comp.parts {
        if let Some(span) = child.accept_span {
            out.push(
                Code::Syntax,
                span,
                format!(
                    "`{}` carries `accept`, which only a scene's part may",
                    child.name
                ),
                "a part accepts a warning about its own design in its own top-level `accept`"
                    .into(),
            );
        }
    }
    if let Some(node) = root.get("open") {
        for name in &part.open {
            if part.pin(name).is_some() {
                continue;
            }
            let span = node
                .items()
                .unwrap_or_default()
                .iter()
                .find(|item| item.str() == Some(name))
                .map_or(node.span, |item| item.span);
            out.push(
                Code::UnknownPin,
                span,
                format!("`open` lists `{name}`, which is not a pin of this part"),
                format!("its pins: {}", part.pin_list()),
            );
        }
    }
    // A part read by path names its model and anchors files by its file's `part`, as
    // `orbe part copy` renames them, so a copy plugs into a breadboard as its catalog part does.
    if !is_id(&part.label)
        && let Some(id) = root.get("part").and_then(Node::str)
        && is_id(id)
    {
        part.mech.model = Some(id.to_string());
    }
    Some(part)
}

/// Pin names in `open`. `shape` has already reported a value of the wrong type, so a list is
/// the only case read here. An empty list is refused: leave `open` out instead.
fn decode_open(node: &Node, out: &mut Findings) -> Vec<String> {
    let Some(items) = node.items() else {
        return Vec::new();
    };
    if items.is_empty() {
        out.push(
            Code::Syntax,
            node.span,
            "`open` is empty",
            "leave `open` out, or name a pin the design leaves open".into(),
        );
        return Vec::new();
    }
    let mut pins = Vec::new();
    for item in items {
        let Some(name) = item.str() else {
            continue;
        };
        if pins.iter().any(|have| have == name) {
            out.push(
                Code::Syntax,
                item.span,
                format!("`open` lists `{name}` twice"),
                "name each pin once".into(),
            );
            continue;
        }
        pins.push(name.to_string());
    }
    pins
}

fn decode_instances(node: &Node, out: &mut Findings) -> Vec<Instance> {
    let Some(props) = node.props() else {
        schema(out, node, "an object of parts by name");
        return Vec::new();
    };
    let mut instances = Vec::new();
    for prop in props {
        name_ok(&prop.key, prop.key_span, NameKind::Below, "part name", out);
        let Some(fields) = prop.value.props() else {
            schema(out, &prop.value, "an object with a `type`");
            continue;
        };
        let mut instance = Instance {
            name: prop.key.clone(),
            name_span: prop.key_span,
            ty: None,
            params: Vec::new(),
            not_simulated: None,
            accept: Vec::new(),
            accept_span: None,
            cuts: Vec::new(),
        };
        for field in fields {
            match field.key.as_str() {
                "type" => match field.value.str() {
                    Some(text) => {
                        instance.ty = classify_type(text, field.value.span, out)
                            .map(|t| (t, field.value.span))
                    }
                    None => schema(out, &field.value, "a part id or a ./ path"),
                },
                "not_simulated" => match field.value.str() {
                    Some(reason) => instance.not_simulated = Some(reason.to_string()),
                    None => schema(
                        out,
                        &field.value,
                        "a string saying why the part is left out",
                    ),
                },
                "accept" => {
                    shape::check(&field.value, &shape::ACCEPTS, Some("accept"), out);
                    instance.accept = decode_accept(&field.value, true, out);
                    instance.accept_span = Some(field.key_span);
                }
                "cuts" => instance.cuts = crate::solder::decode_cuts(&field.value, out),
                _ => instance.params.push(field.clone()),
            }
        }
        if !fields.iter().any(|f| f.key == "type") {
            out.push(
                Code::Type,
                prop.key_span,
                format!("`{}` has no `type`", prop.key),
                "add a part id, as \"type\": \"led-5mm\", or a ./ path to a part file".into(),
            );
        }
        instances.push(instance);
    }
    instances
}

/// A part, Block or registry id: kebab case, starting with a letter, at most 64 characters.
pub fn is_id(text: &str) -> bool {
    text.len() <= 64
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Why a part named as `@<registry>/<id>` is refused, wherever it is named: this orbe reads
/// `@orbefab` only, by bare id.
pub const REGISTRY_ONLY: &str = "this orbe reads the @orbefab registry only";

/// What a name that starts with `@` asks for: a part of a registry, `@<registry>/<id>`, which
/// this orbe refuses. Its bare id when it has one, such as `led-5mm` in `@acme/led-5mm`, and
/// `None` for a form with none to read, such as `@`, `@acme`, `@acme/` or `@acme/LED`. A name
/// that does not start with `@` is not one.
pub fn registry_ref(text: &str) -> Option<Option<&str>> {
    let rest = text.strip_prefix('@')?;
    Some(
        rest.split_once('/')
            .map(|(_, id)| id)
            .filter(|id| is_id(id)),
    )
}

/// The finding for a part named as `@<registry>/<id>` at `span`. `example` writes the bare id
/// back in the form the name was written in, such as `"type": "led-5mm"`. A name with no bare
/// id gets no example.
fn refuse_registry_ref(
    id: Option<&str>,
    span: Span,
    out: &mut Findings,
    example: impl FnOnce(&str) -> String,
) {
    let hint = match id {
        Some(id) => format!("name the part by its id, as {}", example(id)),
        None => "name the part by its id".to_string(),
    };
    out.push(Code::Type, span, REGISTRY_ONLY, hint);
}

/// The finding for a `type` that names `text`, `@<registry>/<id>`, at `span`. A name outside
/// `@orbefab` may be a part of the user's own, which no catalog has.
pub(crate) fn refuse_registry_type(text: &str, span: Span, out: &mut Findings) {
    let id = registry_ref(text).flatten();
    refuse_registry_ref(id, span, out, |id| {
        let own = if text.starts_with("@orbefab/") {
            String::new()
        } else {
            format!(", or a part of your own by its folder, as \"type\": \"./{id}\"")
        };
        format!("\"type\": \"{id}\"{own}")
    });
}

/// A `type` is a bare id or a ./ or ../ path. `@<registry>/<id>` is refused as `orbe add`
/// refuses it: this orbe reads `@orbefab` only, by bare id.
fn classify_type(text: &str, span: Span, out: &mut Findings) -> Option<TypeRef> {
    if text.starts_with('@') {
        refuse_registry_type(text, span, out);
        None
    } else if text.starts_with("./") || text.starts_with("../") {
        Some(TypeRef::Path(text.to_string()))
    } else if is_id(text) {
        Some(TypeRef::Id(text.to_string()))
    } else {
        out.push(
            Code::Type,
            span,
            format!("`{text}` is neither a part id nor a ./ or ../ path"),
            "an id is kebab case, such as `led-5mm`; a path to a part of your own starts with ./"
                .into(),
        );
        None
    }
}

/// A part file's `uses` names each part it is built from by bare id, as `type` does.
fn refuse_registry_uses(uses: &Node, out: &mut Findings) {
    for prop in uses.props().unwrap_or_default() {
        if let Some(id) = registry_ref(&prop.key) {
            let version = prop.value.str().unwrap_or("0.1.0");
            refuse_registry_ref(id, prop.key_span, out, |id| {
                format!("\"uses\": {{ \"{id}\": \"{version}\" }}")
            });
        }
    }
}

fn decode_ref(node: &Node, out: &mut Findings) -> Option<Ref> {
    let Some(text) = node.str() else {
        schema(out, node, "a pin ref such as \"nano.GND\"");
        return None;
    };
    let text = text.strip_prefix('@').unwrap_or(text);
    let segs: Vec<String> = text.split('.').map(str::to_string).collect();
    if segs.iter().any(String::is_empty) {
        out.push(
            Code::Wires,
            node.span,
            format!("`{text}` is not a pin ref"),
            "a pin ref is a part name, a dot and a pin, such as \"nano.D2\"".into(),
        );
        return None;
    }
    Some(Ref {
        text: text.to_string(),
        segs,
        span: node.span,
    })
}

fn decode_wires(sources: &Sources, node: &Node, out: &mut Findings) -> Vec<Wire> {
    let Some(items) = node.items() else {
        schema(out, node, "a list of wires");
        return Vec::new();
    };
    let mut wires: Vec<Wire> = Vec::new();
    for item in items {
        let shape = item
            .items()
            .filter(|e| (2..=3).contains(&e.len()) && e[0].str().is_some() && e[1].str().is_some());
        let Some(elements) = shape else {
            out.push(Code::Wires, item.span, "a wire is two pin refs and an optional hint", "such as [\"nano.D2\", \"btn1.a\"] or [\"r1.b\", \"led1.anode\", { \"kind\": \"jumper\" }]".into());
            continue;
        };
        let (kind, length) = elements
            .get(2)
            .map_or(("jumper", None), |hint| decode_wire_hint(hint, out));
        let (Some(a), Some(b)) = (decode_ref(&elements[0], out), decode_ref(&elements[1], out))
        else {
            continue;
        };
        if a.text == b.text {
            out.push(
                Code::Wires,
                item.span,
                format!("this wire joins `{}` to itself", a.text),
                "name two different pins".into(),
            );
            continue;
        }
        if let Some(first) = wires.iter().find(|w| {
            let [x, y] = &w.ends;
            (x.text == a.text && y.text == b.text) || (x.text == b.text && y.text == a.text)
        }) {
            out.push(
                Code::Duplicate,
                item.span,
                format!("the wire from `{}` to `{}` is listed twice", a.text, b.text),
                format!(
                    "the first is at {}; remove one",
                    sources.location(first.ends[0].span)
                ),
            );
            continue;
        }
        wires.push(Wire {
            ends: [a, b],
            span: item.span,
            kind,
            length,
        });
    }
    wires
}

/// The wire's kind, `jumper` when the hint names none or a wrong one, and the length it gives.
fn decode_wire_hint(hint: &Node, out: &mut Findings) -> (&'static str, Option<f64>) {
    let mut kind = "jumper";
    let mut length = None;
    let Some(props) = hint.props() else {
        out.push(
            Code::Wires,
            hint.span,
            format!("a wire's hint is an object, found {}", hint.what()),
            "such as { \"kind\": \"trace\" }".into(),
        );
        return (kind, length);
    };
    for prop in props {
        match prop.key.as_str() {
            "kind" => match prop.value.str() {
                Some(written) if WIRE_KINDS.contains(&written) => {
                    kind = WIRE_KINDS
                        .iter()
                        .find(|k| **k == written)
                        .copied()
                        .unwrap_or(kind);
                }
                Some(written) => out.push(
                    Code::Wires,
                    prop.value.span,
                    format!("`{written}` is not a wire kind"),
                    format!(
                        "{}the kinds are jumper, trace, contact, under and bridge",
                        did_you_mean(written, WIRE_KINDS.iter().copied(), "")
                    ),
                ),
                None => out.push(
                    Code::Wires,
                    prop.value.span,
                    "a wire's kind is a string",
                    "the kinds are jumper, trace and contact".into(),
                ),
            },
            "color" => {
                if prop.value.str().is_none() {
                    out.push(
                        Code::Wires,
                        prop.value.span,
                        "a wire's color is a string",
                        "name a color, such as \"red\"".into(),
                    );
                }
            }
            "length" => {
                let parsed = prop
                    .value
                    .str()
                    .ok_or_else(|| "a wire's length is a string".to_string())
                    .and_then(|text| crate::units::parse(text, crate::units::Unit::Meter, 0))
                    .and_then(|meters| {
                        (meters > 0.0 && meters <= MAX_WIRE_M)
                            .then_some(meters)
                            .ok_or_else(|| "a wire's length is over 0 and at most 10 m".into())
                    });
                match parsed {
                    Ok(meters) => length = Some(meters),
                    Err(why) => out.push(
                        Code::Wires,
                        prop.value.span,
                        why,
                        "give the length with its unit, such as \"20cm\"".into(),
                    ),
                }
            }
            key => out.push(
                Code::Wires,
                prop.key_span,
                format!("a wire's hint has no key `{key}`"),
                format!(
                    "{}its keys are kind, color and length",
                    did_you_mean(key, ["kind", "color", "length"], "")
                ),
            ),
        }
    }
    (kind, length)
}

/// Checks every placement, and returns the scene's plugs, mates and mounts. Only a scene plugs,
/// mates or mounts a part, so `scene` says whether this is a scene's layout or a part's.
fn decode_layout(
    node: &Node,
    comp: &Comp,
    scene: bool,
    out: &mut Findings,
) -> (Vec<Plug>, Vec<Mate>, Vec<Mount>) {
    let mut plugs = Vec::new();
    let mut mates = Vec::new();
    let mut mounts = Vec::new();
    let Some(props) = node.props() else {
        out.push(
            Code::Layout,
            node.span,
            "`layout` is an object of placements by part name",
            "each key is a part name and each value is { \"at\": [x, y] }".into(),
        );
        return (plugs, mates, mounts);
    };
    let keys: &[&str] = match (scene, preview::OPEN) {
        (true, true) => &["at", "rotate", "on", "sockets", "mate", "mount"],
        (true, false) => &["at", "rotate", "on", "sockets", "mate"],
        (false, _) => &["at", "rotate"],
    };
    for prop in props {
        if !comp.parts.iter().any(|i| i.name == prop.key) {
            let hint = did_you_mean(&prop.key, comp.parts.iter().map(|i| i.name.as_str()), "");
            out.push(
                Code::Layout,
                prop.key_span,
                format!("there is no part named `{}` to place", prop.key),
                format!("{hint}a layout entry is keyed by a name in `parts`"),
            );
        }
        let Some(fields) = prop.value.props() else {
            out.push(
                Code::Layout,
                prop.value.span,
                "a placement is an object, such as { \"at\": [38, 12] }",
                "write { \"at\": [x, y] }".into(),
            );
            continue;
        };
        let mated = fields.iter().any(|f| f.key == "mate");
        let mounted = preview::OPEN && fields.iter().any(|f| f.key == "mount");
        for field in fields {
            let numbers = |lens: &[usize]| {
                field.value.items().is_some_and(|i| {
                    lens.contains(&i.len()) && i.iter().all(|n| n.number().is_some())
                })
            };
            match (field.key.as_str(), scene) {
                ("at", _) if numbers(&[2, 3]) => {
                    let vals: Vec<f64> = field
                        .value
                        .items()
                        .into_iter()
                        .flatten()
                        .filter_map(Node::number)
                        .collect();
                    mechanics::in_bound(
                        out,
                        Code::Layout,
                        field.value.span,
                        &vals,
                        mechanics::LENGTH_MM,
                        "mm",
                        "`at`",
                    );
                }
                ("at", _) => out.push(
                    Code::Layout,
                    field.value.span,
                    "`at` is [x, y] or [x, y, z] in mm",
                    "write [x, y] or [x, y, z]".into(),
                ),
                ("rotate", _) if numbers(&[3]) => {
                    let vals: Vec<f64> = field
                        .value
                        .items()
                        .into_iter()
                        .flatten()
                        .filter_map(Node::number)
                        .collect();
                    mechanics::in_bound(
                        out,
                        Code::Layout,
                        field.value.span,
                        &vals,
                        mechanics::TURN_DEG,
                        "degrees",
                        "`rotate`",
                    );
                }
                ("rotate", _) => out.push(
                    Code::Layout,
                    field.value.span,
                    "`rotate` is [rx, ry, rz] in degrees",
                    "write [rx, ry, rz]".into(),
                ),
                // `mate` or `mount` reports a part that also has `on`.
                ("sockets", true) => {}
                ("on", true) if mated || mounted => {}
                ("on", true) => {
                    if let Some(plug) = decode_on(&prop.key, &prop.value, field, out) {
                        plugs.push(plug);
                    }
                }
                ("on", false) => out.push(
                    Code::Layout,
                    field.key_span,
                    "only a scene's layout plugs a part in with `on`",
                    "place a part's child with `at` and `rotate`".into(),
                ),
                // `mount` reports a part that also has `mate`.
                ("mate", true) if mounted => {}
                ("mate", true) => {
                    if let Some(mate) = decode_mate(&prop.key, &prop.value, field, out) {
                        mates.push(mate);
                    }
                }
                ("mate", false) => out.push(
                    Code::Layout,
                    field.key_span,
                    "only a scene's layout mates a part with `mate`",
                    "place a part's child with `at` and `rotate`".into(),
                ),
                ("mount", true) if preview::OPEN => {
                    let mount = mechanics::decode_mount(&prop.key, &prop.value, field, out);
                    mounts.extend(mount);
                }
                ("mount", false) if preview::OPEN => out.push(
                    Code::Layout,
                    field.key_span,
                    "only a scene's layout mounts a part with `mount`",
                    "place a part's child with `at` and `rotate`".into(),
                ),
                (key, _) => out.push(
                    Code::Layout,
                    field.key_span,
                    format!("a placement has no key `{key}`"),
                    format!(
                        "{}its keys are {}",
                        did_you_mean(key, keys.iter().copied(), ""),
                        and_list(keys)
                    ),
                ),
            }
        }
    }
    (plugs, mates, mounts)
}

/// `"mate": "<part>"` or `"mate": "<board>.<child>"`: the named part's connector takes this
/// one's. The mate places the part, so it takes no `at`, `rotate` or `on`.
fn decode_mate(name: &str, placement: &Node, mate: &Prop, out: &mut Findings) -> Option<Mate> {
    let mut placed = true;
    for field in placement.props().unwrap_or_default() {
        let hint = match field.key.as_str() {
            "at" => "`mate` places it on the part it mates with",
            "rotate" => "`mate` turns it to face the part it mates with",
            "on" => "a part is plugged into a board or mated, not both",
            _ => continue,
        };
        out.push(
            Code::Layout,
            field.key_span,
            format!("`{name}` has both `{}` and `mate`; {hint}", field.key),
            format!("remove `{}`", field.key),
        );
        placed = false;
    }
    let target = decode_part_path(&mate.value, out)?;
    placed.then_some(Mate {
        name: name.to_string(),
        target,
    })
}

/// The part a `mate` names: a scene part, or a part inside one, such as "nano.usb".
fn decode_part_path(node: &Node, out: &mut Findings) -> Option<Ref> {
    let Some(text) = node.str() else {
        schema(out, node, "a part such as \"nano.usb\"");
        return None;
    };
    let segs: Vec<String> = text.split('.').map(str::to_string).collect();
    if segs.iter().any(String::is_empty) {
        out.push(
            Code::Layout,
            node.span,
            match text {
                "" => "`mate` names no part".to_string(),
                _ => format!("`{text}` is not a part path"),
            },
            "name a part in \"parts\", or a board's part, such as \"nano.usb\"".into(),
        );
        return None;
    }
    Some(Ref {
        text: text.to_string(),
        segs,
        span: node.span,
    })
}

/// A part's `mate`. `shape` has checked each key's type and `as`.
fn decode_mate_decl(node: &Node, out: &mut Findings) -> Option<MateDecl> {
    node.props()?;
    let kind = node.get("kind").and_then(Node::str);
    let as_ = match node.get("as").and_then(Node::str) {
        Some("plug") => Some(MateAs::Plug),
        Some("socket") => Some(MateAs::Socket),
        _ => None,
    };
    let mut ok = true;
    for key in ["kind", "as"] {
        if node.get(key).is_none() {
            out.push(
                Code::Syntax,
                node.span,
                format!("`mate` has no `{key}`"),
                "write \"mate\": { \"kind\": \"usb-mini-b\", \"as\": \"socket\", \"at\": [x, y, z], \"rotate\": [rx, ry, rz] }".into(),
            );
            ok = false;
        }
    }
    let mut frame = [[0.0; 3]; 2];
    for (index, (key, what)) in [
        ("at", "[x, y, z] in mm"),
        ("rotate", "[rx, ry, rz] in degrees"),
    ]
    .into_iter()
    .enumerate()
    {
        let Some(value) = node.get(key) else { continue };
        let numbers: Option<Vec<f64>> = value
            .items()
            .and_then(|items| items.iter().map(Node::number).collect());
        match numbers.as_deref() {
            Some(&[x, y, z]) => {
                let got = [x, y, z];
                let (bound, unit) = if key == "at" {
                    (mechanics::LENGTH_MM, "mm")
                } else {
                    (mechanics::TURN_DEG, "degrees")
                };
                if mechanics::in_bound(
                    out,
                    Code::Syntax,
                    value.span,
                    &got,
                    bound,
                    unit,
                    &format!("`mate.{key}`"),
                ) {
                    frame[index] = got;
                } else {
                    ok = false;
                }
            }
            _ => {
                out.push(
                    Code::Syntax,
                    value.span,
                    format!("`mate.{key}` is {what}"),
                    format!("write {what}"),
                );
                ok = false;
            }
        }
    }
    if let Some(written) = node
        .get("kind")
        .filter(|_| kind.is_some_and(|id| !is_id(id)))
    {
        out.push(
            Code::Syntax,
            written.span,
            "`kind` is the connector's id, such as \"usb-mini-b\"",
            "write a connector id".into(),
        );
        ok = false;
    }
    let plug = node.get("plug").and_then(Node::str).map(str::to_string);
    if let Some(node) = node.get("plug") {
        if as_ == Some(MateAs::Plug) {
            out.push(
                Code::Syntax,
                node.span,
                "only a socket names its `plug`",
                "remove `plug`, or write \"as\": \"socket\"".into(),
            );
            ok = false;
        } else if plug.as_deref().is_some_and(|id| !is_id(id)) {
            out.push(
                Code::Syntax,
                node.span,
                "`plug` is the id of the part that plugs in, such as \"usb-cable-mini-b\"",
                "write a part id".into(),
            );
            ok = false;
        }
    }
    let (Some(kind), Some(as_), true) = (kind, as_, ok) else {
        return None;
    };
    Some(MateDecl {
        kind: kind.to_string(),
        as_,
        at: frame[0],
        rotate: frame[1],
        plug,
    })
}

/// `"on": { "<pin>": "<board>.<hole>" }`, with the placement's `rotate` about Z only.
fn decode_on(name: &str, placement: &Node, on: &Prop, out: &mut Findings) -> Option<Plug> {
    let example =
        "write \"on\": { \"<pin>\": \"<board>.<hole>\" }, such as { \"anode\": \"bb.f20\" }";
    if let Some(at) = placement
        .props()
        .and_then(|p| p.iter().find(|f| f.key == "at"))
    {
        out.push(
            Code::Layout,
            at.key_span,
            format!("`{name}` has both `at` and `on`; `on` places it on the board"),
            "remove `at`".into(),
        );
        return None;
    }
    let turn_about_z = || {
        let angles = placement.get("rotate").and_then(Node::items);
        let angle = angles
            .and_then(|angles| angles.get(2))
            .and_then(Node::number);
        angle.unwrap_or(0.0)
    };
    if on.value.str().is_some() {
        let hole = decode_ref(&on.value, out)?;
        if hole.segs.len() != 2 {
            out.push(
                Code::Layout,
                on.value.span,
                format!("`{}` is not a footprint", hole.text),
                "name a board and a footprint on it, such as \"pcb.R1\"".into(),
            );
            return None;
        }
        return Some(Plug {
            name: name.to_string(),
            span: on.value.span,
            pin: String::new(),
            pin_span: on.value.span,
            hole,
            turn: turn_about_z(),
            sockets: false,
            pads: Some(Pads::Numbers),
        });
    }
    if let Some(props) = on.value.props().filter(|p| p.len() > 1) {
        let mut named = Vec::new();
        for prop in props {
            let hole = decode_ref(&prop.value, out).filter(|hole| hole.segs.len() == 2)?;
            named.push((prop.key.clone(), prop.key_span, hole));
        }
        let (pin, pin_span, hole) = named[0].clone();
        return Some(Plug {
            name: name.to_string(),
            span: on.value.span,
            pin,
            pin_span,
            hole,
            turn: turn_about_z(),
            sockets: false,
            pads: Some(Pads::Named(named)),
        });
    }
    let entries = on.value.props().filter(|p| p.len() == 1);
    let Some([entry]) = entries else {
        out.push(
            Code::Layout,
            on.value.span,
            "`on` names one pin and the hole its leg goes into",
            example.into(),
        );
        return None;
    };
    let hole = decode_ref(&entry.value, out)?;
    if hole.segs.len() != 2 {
        out.push(
            Code::Layout,
            entry.value.span,
            format!(
                "`{}` is not a hole; a hole is a board's name and the hole, such as \"bb.f20\"",
                hole.text
            ),
            example.into(),
        );
        return None;
    }
    let mut turn = 0.0;
    if let Some(rotate) = placement.get("rotate") {
        let angles: Option<Vec<f64>> = rotate
            .items()
            .and_then(|items| items.iter().map(Node::number).collect());
        if let Some([rx, ry, rz]) = angles.as_deref() {
            if *rx != 0.0 || *ry != 0.0 {
                out.push(
                    Code::Layout,
                    rotate.span,
                    format!("`{name}` sits on a board, so it turns about Z only"),
                    format!("write \"rotate\": [0, 0, {rz}]"),
                );
                return None;
            }
            turn = *rz;
        }
    }
    Some(Plug {
        name: name.to_string(),
        span: on.value.span,
        pin: entry.key.clone(),
        pin_span: entry.key_span,
        hole,
        turn,
        sockets: placement
            .get("sockets")
            .is_some_and(|n| n.to_value() == true),
        pads: None,
    })
}

fn decode_holes(node: &Node) -> Holes {
    let strips = node
        .get("strips")
        .and_then(Node::items)
        .unwrap_or_default()
        .iter()
        .map(|strip| {
            strip
                .items()
                .unwrap_or_default()
                .iter()
                .filter_map(|hole| hole.str().map(str::to_string))
                .collect()
        })
        .collect();
    Holes {
        depth: node.get("depth").and_then(Node::number).unwrap_or(0.0),
        strips,
        wiring: node
            .get("wiring")
            .filter(|wiring| wiring.get("unit").and_then(Node::str) == Some("F"))
            .and_then(|wiring| wiring.get("value"))
            .and_then(Node::number)
            .filter(|farads| farads.is_finite() && *farads >= 0.0)
            .unwrap_or(0.0),
        solder: node.get("solder").and_then(Node::bool).unwrap_or(false),
        functions: (node.get("functions").and_then(Node::props))
            .unwrap_or_default()
            .iter()
            .filter_map(|p| Some((p.key.clone(), p.value.str()?.to_string())))
            .collect(),
    }
}

/// A model's `pin_capacitance`, the farads of each chip pin that the edge check counts, is 0 or
/// more in `F`.
fn check_pin_capacitance(node: &Node, out: &mut Findings) {
    let unit = node.get("unit").and_then(Node::str);
    let value = node.get("value").and_then(Node::number);
    if unit != Some("F") || value.is_none_or(|v| !v.is_finite() || v < 0.0) {
        out.push(
            Code::Syntax,
            node.span,
            "a model's `pin_capacitance` is the farads of each chip pin, 0 or more, in \"F\"",
            "write \"pin_capacitance\": { \"value\": 2e-12, \"unit\": \"F\", \"source\": ... }"
                .into(),
        );
    }
}

/// Each strip lists two or more holes, each a pin of the part on one lead, and no hole is in
/// two strips. A board needs a depth above zero.
fn check_holes(holes: &Holes, node: &Node, part: &Part, out: &mut Findings) {
    let depth = node.get("depth");
    if depth.and_then(Node::number).is_none_or(|d| d <= 0.0) {
        out.push(
            Code::Syntax,
            depth.map_or(node.span, |d| d.span),
            "`holes` needs a `depth` above 0, how far a leg goes in, in mm",
            "write \"depth\": 8".into(),
        );
    }
    if let Some(wiring) = node.get("wiring") {
        let unit = wiring.get("unit").and_then(Node::str);
        let value = wiring.get("value").and_then(Node::number);
        if unit != Some("F") || value.is_none_or(|v| !v.is_finite() || v < 0.0) {
            out.push(
                Code::Syntax,
                wiring.span,
                "a breadboard's `wiring` is the farads each strip adds, 0 or more, in \"F\"",
                "write \"wiring\": { \"value\": 3.5e-12, \"unit\": \"F\", \"source\": ... }".into(),
            );
        }
    }
    for rail in node.get("rails").and_then(Node::props).unwrap_or_default() {
        let is_row = |hole: &String| {
            hole.strip_prefix(rail.key.as_str())
                .is_some_and(|n| n.parse::<u32>().is_ok())
        };
        if !holes.strips.iter().flatten().any(is_row) {
            out.push(
                Code::Syntax,
                rail.key_span,
                format!("`rails` names the row `{}`, which no strip holds", rail.key),
                "name each rail by the letter of its holes, as \"W\": \"+\"".into(),
            );
        }
    }
    let items = node.get("strips").and_then(Node::items).unwrap_or_default();
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, (strip, written)) in holes.strips.iter().zip(items).enumerate() {
        if strip.len() < 2 {
            out.push(
                Code::Syntax,
                written.span,
                "a strip joins two or more holes",
                "list every hole one clip joins, such as [\"a1\", \"b1\", \"c1\", \"d1\", \"e1\"]"
                    .into(),
            );
        }
        for hole in strip {
            let one_lead = part
                .pin(hole)
                .is_some_and(|pin| matches!(pin.def, PinDef::Leads));
            if !one_lead {
                out.push(
                    Code::UnknownPin,
                    written.span,
                    format!(
                        "strip {} lists `{hole}`, which is not a pin of this part",
                        index + 1
                    ),
                    "each hole is a pin with one lead, as \"a1\": [1]".into(),
                );
            }
            if let Some(first) = seen.insert(hole, index) {
                out.push(
                    Code::Duplicate,
                    written.span,
                    format!("`{hole}` is in strips {} and {}", first + 1, index + 1),
                    "a hole sits in one strip".into(),
                );
            }
        }
    }
}

/// Each mark says `what` the eye sees, and where: by one of the part's pins, by a socket inside
/// it, or facing `toward` a way in the part's own frame.
fn check_marks(node: &Node, part: &Part, out: &mut Findings) {
    for item in node.items().unwrap_or_default() {
        if item.props().is_none() {
            continue;
        }
        let (pin, socket, toward) = (item.get("pin"), item.get("socket"), item.get("toward"));
        let places = [pin, socket, toward].into_iter().flatten().count();
        if item.get("what").is_none() || places != 1 {
            out.push(
                Code::Syntax,
                item.span,
                "a mark has `what` the eye sees, and one of the `pin` it is by, the `socket` it is by, or the way it faces `toward`",
                "write { \"what\": \"stripe\", \"pin\": \"cathode\" } or { \"what\": \"flat face\", \"toward\": [0, -1, 0] }".into(),
            );
        }
        if let Some(name) = pin.and_then(Node::str)
            && part.pin(name).is_none()
        {
            out.push(
                Code::UnknownPin,
                item.span,
                format!("a mark is by `{name}`, which is not a pin of this part"),
                format!("its pins: {}", part.pin_list()),
            );
        }
        if let Some(name) = socket.and_then(Node::str)
            && !part.comp.parts.iter().any(|child| child.name == name)
        {
            out.push(
                Code::Syntax,
                item.span,
                format!("a mark is by the socket `{name}`, which is not in `parts`"),
                "name the socket as `parts` does".into(),
            );
        }
        if let Some(way) = toward {
            let way: Option<Vec<f64>> = way
                .items()
                .map(|items| items.iter().filter_map(Node::number).collect());
            let long = way.as_deref().map(|w| w.iter().map(|v| v * v).sum::<f64>());
            if way.is_some_and(|w| w.len() != 3) || long.is_some_and(|l| (l - 1.0).abs() > 1e-6) {
                out.push(
                    Code::Syntax,
                    item.span,
                    "`toward` is a unit vector in the part's own frame",
                    "write three numbers, such as [0, -1, 0]".into(),
                );
            }
        }
    }
}

fn decode_nets(node: &Node, out: &mut Findings) -> Vec<(String, Span, Ref)> {
    let Some(props) = node.props() else {
        schema(out, node, "an object of net names to pin refs");
        return Vec::new();
    };
    let mut nets = Vec::new();
    for prop in props {
        if name_ok(&prop.key, prop.key_span, NameKind::Apart, "net name", out)
            && let Some(r) = decode_ref(&prop.value, out)
        {
            nets.push((prop.key.clone(), prop.key_span, r));
        }
    }
    nets
}

fn decode_sim(node: &Node, scene: &mut Scene, out: &mut Findings) {
    let Some(props) = node.props() else {
        schema(out, node, "an object");
        return;
    };
    for prop in props {
        let value = &prop.value;
        match prop.key.as_str() {
            "seed" => match value.to_value().as_u64() {
                Some(seed) => scene.seed = seed,
                None => schema(out, value, "an unsigned integer"),
            },
            "max_step" => {
                let ps = match (value.str(), value.number()) {
                    (Some(text), _) => units::parse(text, Unit::Second, 12),
                    (None, Some(seconds)) => units::parse(&seconds.to_string(), Unit::Second, 12),
                    _ => Err(format!("found {}", value.what())),
                };
                match ps {
                    Ok(ps) if (1000.0..=STOP_PS as f64).contains(&ps) => {
                        scene.max_step_ps = ps.round() as u64
                    }
                    Ok(_) => out.push(
                        Code::Syntax,
                        value.span,
                        "`max_step` is from 1 ns to 2 hours",
                        "write a duration such as \"10ms\"".into(),
                    ),
                    Err(reason) => out.push(
                        Code::Syntax,
                        value.span,
                        format!("`max_step` is a duration, such as \"10ms\": {reason}"),
                        "write a duration such as \"10ms\"".into(),
                    ),
                }
            }
            _ => unknown_key(out, prop, &["seed", "max_step"], "`sim`"),
        }
    }
}

const WORLD_KEYS: &[&str] = &["initial", "steps"];
const STEP_KEYS: &[&str] = &["at", "to"];

/// `"world": { "light": 300, "temperature": { "initial": 25, "steps": [{ "at": "2s", "to": 30 }] } }`.
/// A value is a number in its quantity's unit. Steps come at least 2 ns apart, after t = 0 and
/// before the 2-hour stop, and each changes the value.
fn decode_world(node: &Node, out: &mut Findings) -> Vec<Ambient> {
    let Some(props) = node.props() else {
        schema(out, node, "an object of world quantities by name");
        return Vec::new();
    };
    let names: Vec<&str> = Quantity::ALL.iter().map(|q| q.name()).collect();
    let mut world = Vec::new();
    for prop in props {
        let Some(quantity) = Quantity::parse(&prop.key) else {
            let hint = did_you_mean(&prop.key, names.iter().copied(), "");
            out.push(
                Code::World,
                prop.key_span,
                format!("`{}` is not a world quantity", prop.key),
                format!("{hint}the quantities are {}", and_list(&names)),
            );
            continue;
        };
        if let Some(ambient) = decode_ambient(quantity, &prop.value, out) {
            world.push(ambient);
        }
    }
    world
}

fn decode_ambient(quantity: Quantity, node: &Node, out: &mut Findings) -> Option<Ambient> {
    if node.number().is_some() {
        let initial = world_value(quantity, node, out)?;
        return Some(Ambient {
            quantity,
            initial,
            steps: Vec::new(),
        });
    }
    let Some(props) = node.props() else {
        schema(
            out,
            node,
            &format!(
                "a number in {}, or {{ \"initial\", \"steps\" }}",
                quantity.unit()
            ),
        );
        return None;
    };
    let mut initial = None;
    let mut steps = Some(Vec::new());
    for prop in props {
        match prop.key.as_str() {
            "initial" => initial = world_value(quantity, &prop.value, out),
            "steps" => steps = decode_steps(quantity, &prop.value, out),
            _ => unknown_key(out, prop, WORLD_KEYS, &format!("`{}`", quantity.name())),
        }
    }
    if node.get("initial").is_none() {
        out.push(
            Code::Syntax,
            node.span,
            format!("`{}` has no `initial`", quantity.name()),
            format!("add \"initial\": {}", quantity.row().default),
        );
    }
    let initial = initial?;
    let steps = steps?;
    let mut ok = true;
    let mut last: Option<(u64, f64)> = None;
    for (index, &(at, to)) in steps.iter().enumerate() {
        let (before_ps, before) = last.unwrap_or((0, initial));
        let problem = if last.is_some() && at < before_ps + MIN_GAP_PS {
            Some(
                "is not at least 2 ns after the step before it; steps go in order of `at`"
                    .to_string(),
            )
        } else if to == before {
            Some(format!("does not change {}", quantity.name()))
        } else {
            None
        };
        if let Some(problem) = problem {
            ok = false;
            let span = node
                .get("steps")
                .and_then(Node::items)
                .and_then(|items| items.get(index))
                .map_or(node.span, |item| item.span);
            out.push(
                Code::World,
                span,
                format!("step {index} of `{}` {problem}", quantity.name()),
                "give each step a later `at` and a new `to`".into(),
            );
        }
        last = Some((at, to));
    }
    ok.then_some(Ambient {
        quantity,
        initial,
        steps,
    })
}

fn decode_steps(quantity: Quantity, node: &Node, out: &mut Findings) -> Option<Vec<(u64, f64)>> {
    let Some(items) = node.items() else {
        schema(out, node, "a list of { \"at\", \"to\" }");
        return None;
    };
    let mut steps = Vec::new();
    let mut ok = true;
    for item in items {
        let Some(props) = item.props() else {
            schema(out, item, "{ \"at\": \"1s\", \"to\": <value> }");
            ok = false;
            continue;
        };
        let mut at = None;
        let mut to = None;
        for prop in props {
            match prop.key.as_str() {
                "at" => at = step_time(&prop.value, out),
                "to" => to = world_value(quantity, &prop.value, out),
                _ => unknown_key(out, prop, STEP_KEYS, "a step"),
            }
        }
        for key in STEP_KEYS {
            if item.get(key).is_none() {
                out.push(
                    Code::Syntax,
                    item.span,
                    format!("a step has no `{key}`"),
                    "write a step as { \"at\": \"1s\", \"to\": <value> }".into(),
                );
            }
        }
        match (at, to) {
            (Some(at), Some(to)) => steps.push((at, to)),
            _ => ok = false,
        }
    }
    ok.then_some(steps)
}

/// A step's time: a duration after t = 0 and before the 2-hour stop, in whole picoseconds.
fn step_time(node: &Node, out: &mut Findings) -> Option<u64> {
    let ps = match node.str() {
        Some(text) => units::parse(text, Unit::Second, 12),
        None => Err(format!("found {}", node.what())),
    };
    match ps {
        Ok(ps) if ps >= 1.0 && ps < STOP_PS as f64 => Some(ps.round() as u64),
        Ok(_) => {
            out.push(
                Code::World,
                node.span,
                "a step's `at` is after 0 and before the 2-hour stop",
                "write a duration such as \"1s\"".into(),
            );
            None
        }
        Err(reason) => {
            out.push(
                Code::Syntax,
                node.span,
                format!("a step's `at` is a duration, such as \"1s\": {reason}"),
                "write a duration such as \"1s\"".into(),
            );
            None
        }
    }
}

/// A number in `quantity`'s unit, inside its range.
fn world_value(quantity: Quantity, node: &Node, out: &mut Findings) -> Option<f64> {
    let row = quantity.row();
    let Some(value) = node.number() else {
        schema(out, node, &format!("a number in {}", row.unit));
        return None;
    };
    if !quantity.holds(value) {
        out.push(
            Code::World,
            node.span,
            format!(
                "{} is from {} to {} {}, not {value}",
                row.name, row.min, row.max, row.unit
            ),
            format!("write a value from {} to {}", row.min, row.max),
        );
        return None;
    }
    Some(value)
}

fn decode_pins(node: &Node, out: &mut Findings) -> Vec<Pin> {
    let Some(props) = node.props() else {
        schema(out, node, "an object of pins by name");
        return Vec::new();
    };
    let mut pins = Vec::new();
    for prop in props {
        name_ok(&prop.key, prop.key_span, NameKind::Pin, "pin", out);
        let value = &prop.value;
        let def = if value
            .items()
            .is_some_and(|i| !i.is_empty() && i.iter().all(|n| n.number().is_some()))
        {
            PinDef::Leads
        } else if value.str().is_some() {
            PinDef::Label(decode_ref(value, out).into_iter().collect())
        } else if let Some(items) = value
            .items()
            .filter(|i| !i.is_empty() && i.iter().all(|n| n.str().is_some()))
        {
            PinDef::Label(items.iter().filter_map(|n| decode_ref(n, out)).collect())
        } else {
            schema(
                out,
                value,
                "lead numbers such as [1, 2], or child pin refs such as \"j2.1\"",
            );
            continue;
        };
        pins.push(Pin {
            name: prop.key.clone(),
            def,
        });
    }
    pins
}

/// Names of the LED bodies in a part whose `model` is several engine parts. A single
/// `"kind": "led"` model has no body name.
fn model_led_names(root: &Node) -> Vec<&str> {
    let Some(model) = root.get("model") else {
        return Vec::new();
    };
    if model.get("kind").is_some() {
        return Vec::new();
    }
    model
        .props()
        .unwrap_or_default()
        .iter()
        .filter(|prop| prop.value.get("kind").and_then(Node::str) == Some("led"))
        .map(|prop| prop.key.as_str())
        .collect()
}

/// Each name a part file gives to another of its own sections: `controls.press.joint` to a key
/// of `joints`, each `view.glow` entry's `by` to a reading or to a named LED in `model`, and
/// each `view.tint` and `view.recolour` entry's `by` and each joint's `by` to a param. A
/// section that is not an object has its own finding.
fn check_own_names(root: &Node, out: &mut Findings) {
    let press = root.get("controls").and_then(|c| c.get("press"));
    let mut names: Vec<(&Node, &str, &str)> = press
        .and_then(|p| p.get("joint"))
        .map(|joint| (joint, "joints", "joint"))
        .into_iter()
        .collect();
    let joints = root.get("joints").and_then(Node::props).unwrap_or_default();
    names.extend(
        joints
            .iter()
            .filter_map(|joint| joint.value.get("by"))
            .filter_map(|by| {
                let name = by.str()?;
                // A child's param, as "x.position", is checked once the child is read.
                if name.contains('.') {
                    return None;
                }
                let readings = root
                    .get("readings")
                    .and_then(Node::props)
                    .unwrap_or_default();
                let angle = readings.iter().any(|prop| {
                    prop.key == name && prop.value.get("of").and_then(Node::str) == Some("angle")
                });
                (!angle).then_some((by, "params", "param"))
            }),
    );
    let view = root.get("view");
    let glow_bodies = model_led_names(root);
    for (list, section, what) in [
        ("glow", "readings", "reading"),
        ("tint", "params", "param"),
        ("recolour", "params", "param"),
        ("screen", "readings", "reading"),
    ] {
        let entries = view.and_then(|v| v.get(list)).and_then(Node::items);
        let by = entries
            .unwrap_or_default()
            .iter()
            .filter_map(|e| e.get("by"));
        names.extend(by.map(|by| (by, section, what)));
    }
    let diffuse = view.and_then(|v| v.get("diffuse")).and_then(Node::items);
    for entry in diffuse.unwrap_or_default() {
        let spread = entry.get("spread");
        // A `spread` that is not a number has its own finding.
        if entry.get("node").is_none()
            || spread.is_none_or(|s| s.number().is_some_and(|mm| mm <= 0.0))
        {
            out.push(
                Code::Syntax,
                spread.unwrap_or(entry).span,
                "a diffuse entry needs a `node` and a `spread` above 0",
                "write how far light runs along the milky body in mm, such as { \"node\": \"band\", \"spread\": 6 }".into(),
            );
        }
    }
    for (node, section, what) in names {
        let Some(name) = node.str() else { continue };
        let props = match root.get(section).map(Node::props) {
            Some(None) => continue,
            found => found.flatten().unwrap_or_default(),
        };
        let keys: Vec<&str> = props.iter().map(|p| p.key.as_str()).collect();
        if keys.contains(&name) || (section == "readings" && glow_bodies.contains(&name)) {
            continue;
        }
        let hint = match keys.as_slice() {
            [] => format!("add `{name}` to `{section}`"),
            [only] => format!(
                "{}its only {what} is {only}",
                did_you_mean(name, keys.iter().copied(), "")
            ),
            _ => format!(
                "{}its {section} are {}",
                did_you_mean(name, keys.iter().copied(), ""),
                and_list(&keys)
            ),
        };
        out.push(
            Code::UnknownRef,
            node.span,
            format!("this part has no {what} named `{name}`"),
            hint,
        );
    }
}

/// A live param is a bounded number param, a number param with a `step` and no bounds, such as
/// an encoder's detent count that a page steps with `-` and `+`, or a bool param, that sets a
/// field the engine changes while a session runs on an engine part in `model`, such as a
/// potentiometer's `/position` or a multi-body part's `/u1/distance`.
fn check_live(part: &Part, out: &mut Findings) {
    for decl in &part.params {
        let Some(span) = decl.live else { continue };
        let missing_bounds = match &decl.kind {
            ParamKind::Number { range, .. } => {
                let unbounded = !range.has_lower() && !range.has_upper();
                let stepped = range.step.is_some() && unbounded;
                !stepped && (!range.has_lower() || !range.has_upper())
            }
            ParamKind::Bool => false,
            _ => continue,
        };
        let problem = if missing_bounds {
            Some((
                "a live param needs both a lower bound (`min` or `min_exclusive`) and an upper bound (`max` or `max_exclusive`), the range `set` and a page's slider take, or a `step` and neither bound, which a page steps with - and +".to_string(),
                "add both bounds, give it a `step` and no bounds, or remove \"live\": true".to_string(),
            ))
        } else {
            check_live_target(part, decl)
        };
        if let Some((message, hint)) = problem {
            out.push(
                Code::Param,
                span,
                format!("param `{}`: {message}", decl.name),
                hint,
            );
        }
    }
}

fn check_live_target(part: &Part, decl: &ParamDecl) -> Option<(String, String)> {
    let check_fields = |kind: &str,
                        prefix: &str,
                        field: Option<&str>|
     -> Option<(String, String)> {
        match orbe_engine::netlist::live_fields(kind) {
            [] => Some((
                format!("the engine changes no field of a `{kind}` while a session runs"),
                "remove \"live\": true".to_string(),
            )),
            fields if field.is_some_and(|f| fields.contains(&f)) => None,
            [only] => Some((
                format!(
                    "the engine changes only `{prefix}/{only}` of a `{kind}` while a session runs"
                ),
                format!("point `sets` at \"{prefix}/{only}\", or remove \"live\": true"),
            )),
            fields => {
                let list = fields
                    .iter()
                    .map(|f| format!("`{prefix}/{f}`"))
                    .collect::<Vec<_>>()
                    .join(", ");
                Some((
                    format!("the engine changes only {list} of a `{kind}` while a session runs"),
                    "point `sets` at one of those fields, or remove \"live\": true".to_string(),
                ))
            }
        }
    };
    match part.bodies.as_slice() {
        [body] if body.name.is_none() => {
            let field = decl
                .sets
                .as_deref()
                .and_then(|s| tokens(s).ok())
                .filter(|t| t.len() == 1)
                .map(|t| t[0]);
            check_fields(&body.kind, "", field)
        }
        bodies if !bodies.is_empty() && bodies.iter().all(|b| b.name.is_some()) => {
            let parsed = decl
                .sets
                .as_deref()
                .and_then(|s| tokens(s).ok())
                .filter(|t| t.len() == 2);
            let Some(segs) = parsed else {
                return Some((
                    "a live param on a multi-part `model` must point `sets` at \"/<body>/<field>\""
                        .to_string(),
                    "point `sets` at a live field of one of this part's model entries, or remove \"live\": true"
                        .to_string(),
                ));
            };
            let (body_name, field) = (segs[0], segs[1]);
            let Some(body) = bodies.iter().find(|b| b.name.as_deref() == Some(body_name)) else {
                return Some((
                    format!("`model` has no entry named `{body_name}`"),
                    "point `sets` at \"/<body>/<field>\" for one of this part's model entries, or remove \"live\": true"
                        .to_string(),
                ));
            };
            check_fields(&body.kind, &format!("/{body_name}"), Some(field))
        }
        _ => Some((
            "a live param sets a field of a part whose `model` is one engine part".to_string(),
            "remove \"live\": true".to_string(),
        )),
    }
}

/// A joint `by` a param follows that param across its range, so the param is a number with both
/// bounds. A `continuous` joint turns `range` degrees for each unit of its param or reading,
/// with no ends, so its param needs no bounds, and only a joint that turns takes it. A joint
/// that turns has its `range` in degrees. A `spring` joint goes back to the middle of its param's
/// range when a hand lets go, so it turns between two ends by a live param. A composite part's
/// joint may follow a child's param and move a child's node, and a continuous joint may follow a
/// param the part hands to a child, which stands for that child's param. Returns those joints that
/// follow a child's param, which the loader checks once it has read the child.
fn check_joints(joints: &Node, part: &Part, out: &mut Findings) -> Vec<ChildJoint> {
    let mut child_joints = Vec::new();
    for joint in joints.props().unwrap_or_default() {
        let continuous = joint.value.get("continuous");
        if let Some(flag) = continuous
            && joint.value.get("turn").is_none()
        {
            out.push(
                Code::Param,
                flag.span,
                format!("joint `{}` is continuous, so it turns", joint.key),
                "give it a \"turn\" axis, or remove \"continuous\"".into(),
            );
        }
        let continuous = continuous.and_then(Node::bool) == Some(true);
        let by = joint.value.get("by");
        let spring = (joint.value.get("spring")).filter(|spring| spring.bool() == Some(true));
        // The loader checks a child's param, as "x.position", once it has read the child.
        let live = by.and_then(Node::str).is_some_and(|name| {
            name.contains('.') || part.param(name).is_some_and(|decl| decl.live.is_some())
        });
        if let Some(spring) = spring
            && (continuous || !live || joint.value.get("turn").is_none())
        {
            let (message, hint) = no_hand(&joint.key);
            out.push(Code::Param, spring.span, message, hint);
        }
        let node = joint.value.get("node");
        // A composite part's joint may follow a child's param, as "x.position", and turn or
        // slide a child's node, as "sw/plunger", one level down.
        let named = [
            by.and_then(|by| Some((by, by.str()?.split_once('.')?, "param", '.'))),
            node.and_then(|node| Some((node, node.str()?.split_once('/')?, "node", '/'))),
        ];
        let mut child_ok = true;
        for (written, (child, inner), what, sep) in named.into_iter().flatten() {
            let problem = if inner.is_empty() || inner.contains(['.', '/']) {
                Some((
                    format!(
                        "joint `{}` names a {what} of a child one level down, as \"<child>{sep}<{what}>\"",
                        joint.key
                    ),
                    format!("name one child of this part and its {what}"),
                ))
            } else if !part.comp.parts.iter().any(|inst| inst.name == child) {
                Some((
                    format!(
                        "joint `{}` names `{child}`, which is not one of this part's `parts`",
                        joint.key
                    ),
                    "name a child this part's `parts` holds".to_string(),
                ))
            } else {
                None
            };
            if let Some((message, hint)) = problem {
                child_ok = false;
                out.push(Code::Param, written.span, message, hint);
            }
        }
        if child_ok
            && let Some(by) = by
            && let Some((child, param)) = by.str().and_then(|name| name.split_once('.'))
        {
            child_joints.push(ChildJoint {
                joint: joint.key.clone(),
                child: child.to_string(),
                param: param.to_string(),
                continuous,
                spring: spring.is_some(),
                span: by.span,
            });
        }
        if let Some(by) = joint.value.get("by")
            && let Some(name) = by.str()
            && let Some(decl) = part.param(name)
            && matches!(decl.kind, ParamKind::Through)
            && continuous
        {
            // A param the part hands to a child stands for that child's param, which the loader
            // checks once it has read the child.
            for child in &part.comp.parts {
                for prop in &child.params {
                    if passed(&prop.value) == Some(name) {
                        child_joints.push(ChildJoint {
                            joint: joint.key.clone(),
                            child: child.name.clone(),
                            param: prop.key.clone(),
                            continuous,
                            spring: false,
                            span: by.span,
                        });
                    }
                }
            }
        } else if let Some(by) = joint.value.get("by")
            && let Some(name) = by.str()
            && let Some(decl) = part.param(name)
        {
            let bounded = matches!(
                decl.kind,
                ParamKind::Number { range, .. } if continuous || (range.has_lower() && range.has_upper())
            );
            if !bounded {
                let message = format!(
                    "joint `{}` follows param `{name}`, which is not a bounded number",
                    joint.key
                );
                out.push(
                    Code::Param,
                    by.span,
                    message,
                    format!("give `{name}` both bounds, or remove `by`"),
                );
            }
        }
        let unit = joint.value.get("range").and_then(|range| range.get("unit"));
        if joint.value.get("turn").is_some()
            && let Some(unit) = unit
            && unit.str() != Some("deg")
        {
            out.push(
                Code::Param,
                unit.span,
                format!("joint `{}` turns, so its `range` is in deg", joint.key),
                "write the range in degrees, as \"unit\": \"deg\"".into(),
            );
        }
    }
    child_joints
}

/// Why the joint `name` cannot spring back, and what to do: no hand moves it.
pub(crate) fn no_hand(name: &str) -> (String, String) {
    (
        format!(
            "joint `{name}` springs back when a hand lets go, so it turns between two ends by a live param"
        ),
        "give it a \"turn\" axis and a `by` that names a live param with both bounds, or remove \"spring\""
            .to_string(),
    )
}

/// The engine kinds that show a shaft angle, which a reading `"of": "angle"` reads.
const ANGLE_KINDS: [&str; 2] = ["sg90", "quadrature_encoder"];

/// Only a servo or an encoder has a shaft angle, so `"of": "angle"` needs a model of one of
/// [`ANGLE_KINDS`].
fn check_angle_kind(readings: &Node, model: Option<&Node>, out: &mut Findings) {
    let kind = model.and_then(|m| m.get("kind")).and_then(Node::str);
    if kind.is_some_and(|kind| ANGLE_KINDS.contains(&kind)) {
        return;
    }
    for prop in readings.props().unwrap_or_default() {
        if let Some(of) = prop.value.get("of").filter(|of| of.str() == Some("angle")) {
            out.push(
                Code::Syntax,
                of.span,
                format!(
                    "reading `{}` takes \"of\": \"angle\" only on a part whose model is `sg90` or `quadrature_encoder`",
                    prop.key
                ),
                "read an angle only from a servo or an encoder, whose \"model\" has \"kind\": \"sg90\" or \"quadrature_encoder\""
                    .to_string(),
            );
        }
    }
}

/// Only an LED chain has a colour, so `"of": "rgb"` needs a model of kind `ws2812`.
fn check_rgb_kind(readings: &Node, model: Option<&Node>, out: &mut Findings) {
    let kind = model.and_then(|m| m.get("kind")).and_then(Node::str);
    if kind == Some("ws2812") {
        return;
    }
    for prop in readings.props().unwrap_or_default() {
        if let Some(of) = prop.value.get("of").filter(|of| of.str() == Some("rgb")) {
            out.push(
                Code::Syntax,
                of.span,
                format!("reading `{}` takes \"of\": \"rgb\" only on a part whose model is `ws2812`", prop.key),
                "read a colour only from an addressable LED, whose \"model\" has \"kind\": \"ws2812\"".to_string(),
            );
        }
    }
}

/// Each reading `"of": "screen"`, by its key and its `of` node.
fn screen_readings(readings: &Node) -> impl Iterator<Item = (&str, &Node)> {
    readings
        .props()
        .unwrap_or_default()
        .iter()
        .filter_map(|prop| {
            let of = prop
                .value
                .get("of")
                .filter(|of| of.str() == Some("screen"))?;
            Some((prop.key.as_str(), of))
        })
}

/// Only a screen controller has a screen, so `"of": "screen"` needs a model of a kind that
/// shows one.
fn check_screen_kind(readings: &Node, model: Option<&Node>, out: &mut Findings) {
    let kind = model.and_then(|m| m.get("kind")).and_then(Node::str);
    // A glass kind that a part may not name yet is reported on the model, not here.
    if kind
        .is_some_and(|kind| SCREEN_KINDS.contains(&kind) || orbe_engine::display::has_glass(kind))
    {
        return;
    }
    let named: Vec<String> = SCREEN_KINDS
        .iter()
        .map(|kind| format!("\"{kind}\""))
        .collect();
    for (key, of) in screen_readings(readings) {
        out.push(
            Code::Syntax,
            of.span,
            format!(
                "reading `{key}` takes \"of\": \"screen\" only on a part whose model shows a screen"
            ),
            format!(
                "read a screen only from a part whose \"model\" has \"kind\": {}",
                and_list(&named.iter().map(String::as_str).collect::<Vec<_>>())
            ),
        );
    }
}

/// `"of": "text"` and `"of": "backlight"` read a character LCD controller, either directly on
/// its leaf part or on a module assembled from one.
fn check_text_and_backlight_kind(
    readings: &Node,
    model: Option<&Node>,
    has_parts: bool,
    out: &mut Findings,
) {
    let kind = model.and_then(|m| m.get("kind")).and_then(Node::str);
    if has_parts || kind.is_some_and(|k| TEXT_KINDS.contains(&k)) {
        return;
    }
    for prop in readings.props().unwrap_or_default() {
        let Some(of) = prop.value.get("of") else {
            continue;
        };
        let Some(reading_kind) = of.str().filter(|s| matches!(*s, "text" | "backlight")) else {
            continue;
        };
        out.push(
            Code::Syntax,
            of.span,
            format!(
                "reading `{}` takes \"of\": \"{reading_kind}\" only on a character LCD part or module",
                prop.key
            ),
            format!(
                "read `{reading_kind}` only from a part whose \"model\" has \"kind\": {}, or a module holding one",
                and_list(
                    &TEXT_KINDS
                        .map(|k| format!("\"{k}\""))
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                )
            ),
        );
    }
}

fn decode_reading_names(node: &Node, out: &mut Findings) {
    for prop in node.props().unwrap_or_default() {
        name_ok(&prop.key, prop.key_span, NameKind::Reading, "reading", out);
    }
}

/// Each entry's reason with the pins it lists. `shape` reports the types.
fn decode_not_simulated(node: &Node, out: &mut Findings) -> Vec<(String, Vec<String>)> {
    let mut entries = Vec::new();
    for item in node.items().unwrap_or_default() {
        if item.props().is_some() && item.get("why").is_none() {
            out.push(
                Code::Syntax,
                item.span,
                "a not_simulated entry has no `why`",
                "say why it is left out, as \"why\": \"The engine has no temperature.\"".into(),
            );
        }
        let Some(why) = item.get("why").and_then(Node::str) else {
            continue;
        };
        let pins = item.get("pins").and_then(Node::items).unwrap_or_default();
        entries.push((
            why.to_string(),
            pins.iter()
                .filter_map(Node::str)
                .map(str::to_string)
                .collect(),
        ));
    }
    entries
}

/// What a maker does about one margin warning a part gives, as its card's `margin` states it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Margin {
    /// The warning's code, one in the margin group, such as `chip.input_level`.
    pub warning: String,
    /// The fix, in a sentence.
    pub fix: String,
    /// `free`, `small` or `large`, as docs/decisions.md's Outside the guarantee defines them.
    pub size: String,
    /// The catalog part the fix adds, when it adds one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// How often the shortcut fails, in words its `source` supports. `None` when no source
    /// says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub odds: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<serde_json::Value>,
    /// What a maker sees first when the shortcut fails.
    pub first_sign: String,
}

/// Each `margin` entry. An entry needs `warning`, `fix`, `size` and `first_sign`, names a
/// margin warning, and gives `odds` only with the `source` that supports it.
fn decode_margin(node: &Node, out: &mut Findings) -> Vec<Margin> {
    let mut entries = Vec::new();
    for item in node.items().unwrap_or_default() {
        if item.props().is_none() {
            continue;
        }
        let text = |key: &str| item.get(key).and_then(Node::str).map(str::to_string);
        let (Some(warning), Some(fix), Some(size), Some(first_sign)) = (
            text("warning"),
            text("fix"),
            text("size"),
            text("first_sign"),
        ) else {
            out.push(
                Code::Syntax,
                item.span,
                "a margin entry needs `warning`, `fix`, `size` and `first_sign`",
                "give each, as \"warning\": \"chip.input_level\", \"fix\": \"Buffer DIN.\", \"size\": \"small\", \"first_sign\": \"Wrong dots.\"".into(),
            );
            continue;
        };
        if orbe_engine::diagnostic::Group::of(&warning)
            != Some(orbe_engine::diagnostic::Group::Margin)
        {
            let span = item.get("warning").map_or(item.span, |n| n.span);
            out.push(
                Code::Syntax,
                span,
                format!("`{warning}` is not a margin warning"),
                "name a code docs/engine/diagnostics.md puts in the margin group, such as `chip.input_level`".into(),
            );
            continue;
        }
        let odds = text("odds");
        let source = item.get("source").map(Node::to_value);
        if odds.is_some() != source.is_some() {
            out.push(
                Code::Syntax,
                item.span,
                "a margin entry gives `odds` and its `source` together",
                "cite the source the odds rest on, or leave both out, and orbe says it has no data on how often this fails".into(),
            );
            continue;
        }
        entries.push(Margin {
            warning,
            fix,
            size,
            part: text("part"),
            odds,
            source,
            first_sign,
        });
    }
    entries
}

/// A part's `accept` as orbe 0.13.0 published it: the key `accepted_warnings`, and in each
/// entry `code` for `warning`. A published card keeps its bytes, so the reader takes that
/// spelling with the meaning it had, the same `accept`. The tree with both renamed, or `None`
/// when the part does not write the old key, also writes `accept`, or writes the old key in a
/// shape 0.13.0 refused. Only a list of entries that each hold exactly `code`, `pin` and `why`
/// is renamed, so the old key never takes an option added after it, such as `up_to`. Any other
/// shape stays as written, and the reader refuses the old key with its hint.
pub(crate) fn published_accept(root: &Node) -> Option<Node> {
    let props = root.props()?;
    if root.get("accept").is_some() {
        return None;
    }
    let items = root.get("accepted_warnings")?.items()?;
    let published = |item: &Node| {
        item.props().is_some_and(|fields| {
            let mut keys: Vec<&str> = fields.iter().map(|field| field.key.as_str()).collect();
            keys.sort_unstable();
            keys == ["code", "pin", "why"]
        })
    };
    if items.is_empty() || !items.iter().all(published) {
        return None;
    }
    let props = props
        .iter()
        .map(|prop| {
            if prop.key != "accepted_warnings" {
                return prop.clone();
            }
            let mut value = prop.value.clone();
            if let Json::Arr(items) = &mut value.json {
                for item in items {
                    if let Json::Obj(fields) = &mut item.json {
                        for field in fields.iter_mut().filter(|field| field.key == "code") {
                            field.key = "warning".into();
                        }
                    }
                }
            }
            Prop {
                key: "accept".into(),
                key_span: prop.key_span,
                value,
            }
        })
        .collect();
    Some(Node {
        span: root.span,
        json: Json::Obj(props),
    })
}

/// Warnings accepted by design on child pins of a composite part. No wildcards.
/// The warnings a code may bound with `up_to`, each with the unit its bound is in.
const UP_TO: &[(&str, &str)] = &[
    ("rating.voltage", "V"),
    ("rating.current", "A"),
    ("regulator.current_limit", "A"),
    ("rating.power", "W"),
];

/// `accept` entries. On a part (`scene` false), each names a child's pin, such as `led.VDD`.
/// On a scene's part, each names one of its pins, a child part or a quantity, such as `VCC`,
/// `u` or `backlight.i`. Each names one warning code a run can raise, not an orbe limit, its
/// rule when the code checks several, and a reason.
fn decode_accept(node: &Node, scene: bool, out: &mut Findings) -> Vec<Accept> {
    let Some(items) = node.items() else {
        return Vec::new();
    };
    if items.is_empty() {
        out.push(
            Code::Syntax,
            node.span,
            "`accept` is empty",
            "leave `accept` out, or name a warning it accepts".into(),
        );
        return Vec::new();
    }
    let mut entries = Vec::new();
    for item in items {
        let Some(_) = item.props() else { continue };
        for req in ["warning", "pin", "why"] {
            if item.get(req).is_none() {
                out.push(
                    Code::Syntax,
                    item.span,
                    format!("an accept entry has no `{req}`"),
                    "each entry needs `warning`, `pin` and `why`".into(),
                );
            }
        }
        let (Some(code_node), Some(pin_node), Some(why_node)) =
            (item.get("warning"), item.get("pin"), item.get("why"))
        else {
            continue;
        };
        let (Some(code), Some(pin_str), Some(why)) =
            (code_node.str(), pin_node.str(), why_node.str())
        else {
            continue;
        };
        if code.is_empty() || code.contains('*') {
            out.push(
                Code::Syntax,
                code_node.span,
                format!("`{code}` is not a single warning code"),
                "name one exact warning code, such as \"rating.supply_low\"".into(),
            );
            continue;
        }
        match Group::of(code) {
            Some(_) if !Subject::of(code).is_empty() => {}
            Some(Group::OrbeLimit) => {
                out.push(
                    Code::Syntax,
                    code_node.span,
                    format!("`{code}` is an orbe limit, which nothing can accept"),
                    "orbe does not model or run this; the verdict lists it as not fully checked"
                        .into(),
                );
                continue;
            }
            Some(_) => {
                out.push(
                    Code::Syntax,
                    code_node.span,
                    format!("`{code}` is not a warning a run raises, so it cannot be accepted"),
                    "accept a build problem or a margin warning a run raises, such as \"rating.voltage\"".into(),
                );
                continue;
            }
            None => {
                let codes: Vec<&str> = orbe_engine::diagnostic::GROUPS
                    .iter()
                    .filter(|(c, _)| !Subject::of(c).is_empty())
                    .map(|(c, _)| *c)
                    .collect();
                let hint = format!(
                    "{}name a warning code a run raises, such as \"rating.voltage\"",
                    did_you_mean(code, codes.iter().copied(), "")
                );
                out.push(
                    Code::Syntax,
                    code_node.span,
                    format!("`{code}` is not a warning code"),
                    hint,
                );
                continue;
            }
        }
        let rules = orbe_engine::diagnostic::rules(code);
        let rule = match (item.get("rule"), rules.is_empty()) {
            (None, true) => None,
            (Some(rule), true) => {
                out.push(
                    Code::Syntax,
                    rule.span,
                    format!("`{code}` takes no `rule`"),
                    "leave `rule` out".into(),
                );
                continue;
            }
            (None, false) => {
                out.push(
                    Code::Syntax,
                    code_node.span,
                    format!("`{code}` checks several rules, and this entry names none"),
                    format!(
                        "write {{ \"warning\": \"{code}\", \"rule\": \"<rule>\", \"pin\": {}, \"why\": {} }}, with the rule the warning's message names, one of {}",
                        serde_json::Value::from(pin_str),
                        serde_json::Value::from(why),
                        rules.join(", ")
                    ),
                );
                continue;
            }
            (Some(node), false) => {
                let Some(rule) = node.str() else { continue };
                if !rules.contains(&rule) {
                    out.push(
                        Code::Syntax,
                        node.span,
                        format!("`{rule}` is not a rule of `{code}`"),
                        format!(
                            "{}its rules are {}",
                            did_you_mean(rule, rules.iter().copied(), ""),
                            rules.join(", ")
                        ),
                    );
                    continue;
                }
                Some(rule.to_string())
            }
        };
        if why.trim().is_empty() {
            out.push(
                Code::Syntax,
                why_node.span,
                "`why` is empty",
                "say why this warning is accepted".into(),
            );
            continue;
        }
        if pin_str.contains('*') {
            out.push(
                Code::Syntax,
                pin_node.span,
                format!("`{pin_str}` uses a wildcard; name one pin"),
                "name one pin, such as \"led.VDD\"".into(),
            );
            continue;
        }
        let Some(pin) = decode_ref(pin_node, out) else {
            continue;
        };
        if !scene && pin.segs.len() < 2 {
            out.push(
                Code::Syntax,
                pin_node.span,
                format!("`{pin_str}` does not name a child part's pin"),
                "write `<child>.<pin>`, such as \"led.VDD\"".into(),
            );
            continue;
        }
        let up_to = match item.get("up_to") {
            None => None,
            Some(bound) => {
                let Some(unit) = UP_TO.iter().find(|(c, _)| *c == code).map(|(_, u)| *u) else {
                    out.push(
                        Code::Syntax,
                        bound.span,
                        format!("`{code}` takes no `up_to`"),
                        "`up_to` bounds rating.voltage, rating.current, rating.power and regulator.current_limit".into(),
                    );
                    continue;
                };
                let text = bound.str().unwrap_or_default();
                match crate::parse_quantity(text, unit) {
                    Ok(value) if value.is_finite() && value > 0.0 => {
                        Some((value, text.to_string()))
                    }
                    _ => {
                        out.push(
                            Code::Syntax,
                            bound.span,
                            format!("`up_to` is `{text}`, not a positive amount in {unit}"),
                            format!(
                                "write the largest reading it accepts, such as \"{}\"",
                                crate::quantity_example(unit)
                            ),
                        );
                        continue;
                    }
                }
            }
        };
        entries.push(Accept {
            warning: code.to_string(),
            rule,
            pin,
            why: why.to_string(),
            up_to,
            span: pin_node.span,
        });
    }
    entries
}

/// The part's params. `shape` reports an unknown key or a value of the wrong type, so a field
/// written with the wrong type is left out here without a second finding.
fn decode_params(node: &Node, part: &Part, out: &mut Findings) -> Vec<ParamDecl> {
    let mut params = Vec::new();
    for prop in node.props().unwrap_or_default() {
        if prop.key == "type" || prop.key == "not_simulated" || prop.key == "accept" {
            out.push(
                Code::Param,
                prop.key_span,
                format!(
                    "no param may be named `{}`; an instance uses that key itself",
                    prop.key
                ),
                "rename it; an instance already uses that key".into(),
            );
            continue;
        }
        if PARAM_RESERVED.contains(&prop.key.as_str()) {
            out.push(
                Code::Param,
                prop.key_span,
                format!(
                    "no param may be named `{}`; orbe keeps that key for itself",
                    prop.key
                ),
                format!(
                    "name it after what it sets, such as `rom_id` in place of `id`; the reserved names are {}",
                    PARAM_RESERVED.join(", ")
                ),
            );
            continue;
        }
        name_ok(&prop.key, prop.key_span, NameKind::Below, "param", out);
        if prop.value.props().is_none() {
            continue;
        }
        let field = |key: &str| prop.value.get(key);
        let live = field("live")
            .filter(|node| matches!(node.json, Json::Bool(true)))
            .map(|node| node.span);
        let shape = shape::param_shape(&prop.value, out);
        let mut range_ok = true;
        let kind = match shape {
            ParamShape::Choice => {
                ParamKind::Choice(field("choices").map(decode_choices).unwrap_or_default())
            }
            ParamShape::File => match field("as").map(|n| (n, n.str())) {
                Some((_, Some("text"))) => ParamKind::File(FileAs::Text),
                Some((_, Some("blob"))) => ParamKind::File(FileAs::Blob),
                Some(_) => continue,
                None => {
                    out.push(
                        Code::Param,
                        prop.key_span,
                        format!("file param `{}` needs \"as\": \"text\"", prop.key),
                        "add \"as\": \"text\"".into(),
                    );
                    continue;
                }
            },
            ParamShape::Bool => {
                if let Some(node) = field("bool")
                    && node.bool() == Some(false)
                {
                    out.push(
                        Code::Param,
                        node.span,
                        format!("param `{}`: `bool` must be true", prop.key),
                        "write \"bool\": true, or remove `bool`".into(),
                    );
                }
                ParamKind::Bool
            }
            ParamShape::Number => {
                let Some(unit) = field("unit") else { continue };
                let Some(text) = unit.str() else { continue };
                let Some(parsed) = Unit::parse(text) else {
                    out.push(
                        Code::Param,
                        unit.span,
                        "a param's unit is one of ohm, F, H, V, A, s, Hz, W, m, g, deg/s and 1",
                        "use one of ohm, F, H, V, A, s, Hz, W, m, g, deg/s or 1".into(),
                    );
                    continue;
                };
                let min = field("min").and_then(Node::number);
                let max = field("max").and_then(Node::number);
                let above = field("min_exclusive").and_then(Node::number);
                let below = field("max_exclusive").and_then(Node::number);
                let mut step = field("step").and_then(Node::number);
                if min.is_some() && above.is_some() {
                    range_ok = false;
                    let span = field("min").map_or(prop.key_span, |n| n.span);
                    out.push(
                        Code::Param,
                        span,
                        format!(
                            "param `{}` cannot set both `min` and `min_exclusive`",
                            prop.key
                        ),
                        "keep either `min` or `min_exclusive`".into(),
                    );
                }
                if max.is_some() && below.is_some() {
                    range_ok = false;
                    let span = field("max").map_or(prop.key_span, |n| n.span);
                    out.push(
                        Code::Param,
                        span,
                        format!(
                            "param `{}` cannot set both `max` and `max_exclusive`",
                            prop.key
                        ),
                        "keep either `max` or `max_exclusive`".into(),
                    );
                }
                if let Some(s) = step
                    && (!s.is_finite() || s <= 0.0)
                {
                    let span = field("step").map_or(prop.key_span, |n| n.span);
                    out.push(
                        Code::Param,
                        span,
                        format!("param `{}`: `step` must be greater than 0", prop.key),
                        "write a positive step, such as 0.01".into(),
                    );
                    step = None;
                }
                let range = Range {
                    min,
                    max,
                    above,
                    below,
                    step,
                };
                if range_ok && let (Some(lo), Some(hi)) = (range.lower(), range.upper()) {
                    let bad = if range.above.is_some() || range.below.is_some() || live.is_some() {
                        lo >= hi
                    } else {
                        lo > hi
                    };
                    if bad {
                        range_ok = false;
                        out.push(
                            Code::Param,
                            prop.key_span,
                            format!(
                                "param `{}`: lower bound {lo} must be less than upper bound {hi}",
                                prop.key
                            ),
                            "set the lower bound below the upper bound".into(),
                        );
                    }
                }
                if range_ok && let Some(s) = range.step {
                    if let (Some(lo), Some(hi)) = (range.lower(), range.upper()) {
                        let min_steps = if hi == lo {
                            0.0
                        } else if range.above.is_some() && range.below.is_some() {
                            2.0
                        } else {
                            1.0
                        };
                        let divides = crate::params::on_step(hi, lo, s)
                            && libm::round((hi - lo) / s) >= min_steps;
                        if !divides {
                            range_ok = false;
                            let span = field("step").map_or(prop.key_span, |n| n.span);
                            out.push(
                                Code::Param,
                                span,
                                format!(
                                    "param `{}`: `step` {s} does not divide the range from {lo} to {hi}",
                                    prop.key
                                ),
                                format!(
                                    "choose a `step` that divides {hi} - {lo}, or adjust the bounds so {hi} sits on the step grid from {lo}"
                                ),
                            );
                        }
                    } else if let (None, Some(hi)) = (range.lower(), range.max)
                        && !crate::params::on_step(hi, 0.0, s)
                    {
                        range_ok = false;
                        let span = field("step").map_or(prop.key_span, |n| n.span);
                        out.push(
                            Code::Param,
                            span,
                            format!(
                                "param `{}`: `step` {s} does not divide `max` {hi} from 0",
                                prop.key
                            ),
                            format!("choose a `step` that divides {hi}, or adjust `max`"),
                        );
                    }
                }
                ParamKind::Number {
                    unit: parsed,
                    range,
                }
            }
            ParamShape::Through => ParamKind::Through,
        };
        let sets = match kind {
            ParamKind::Number { .. } | ParamKind::Bool | ParamKind::File(_) => {
                field("sets").and_then(Node::str).map(str::to_string)
            }
            ParamKind::Choice(_) | ParamKind::Through => None,
        };
        let required = field("required").is_some_and(|r| r.to_value().as_bool() != Some(false));
        let default = field("default").cloned();
        let through = matches!(kind, ParamKind::Through);
        if !through && default.is_none() && !required {
            out.push(
                Code::Param,
                prop.key_span,
                format!(
                    "param `{}` needs a `default` or \"required\": true",
                    prop.key
                ),
                "add \"default\" or \"required\": true".into(),
            );
        }
        let nowhere = reaches_nothing(&prop.key, through, part);
        if !through
            && !matches!(kind, ParamKind::Choice(_))
            && field("sets").is_none()
            && nowhere.is_none()
        {
            out.push(
                Code::Param,
                prop.key_span,
                format!("param `{}` has no `sets` pointer into `model`", prop.key),
                "add \"sets\": \"/field\" pointing at the model field this param writes".into(),
            );
        }
        if let Some((message, hint)) = nowhere {
            out.push(Code::Param, prop.key_span, message, hint);
        }
        let mut default_refused = false;
        if let Some(default_node) = &default {
            match &kind {
                ParamKind::Number { unit, range } => {
                    if default_node.is_null() {
                        if live.is_some() {
                            default_refused = true;
                            out.push(
                                Code::Param,
                                default_node.span,
                                format!(
                                    "param `{}`: a live param cannot have \"default\": null",
                                    prop.key
                                ),
                                "give it a default value inside its range, or remove \"live\": true"
                                    .into(),
                            );
                        }
                    } else if !default_refused
                        && range_ok
                        && let Err((_, message, hint)) =
                            crate::params::number(*unit, *range, default_node)
                    {
                        default_refused = true;
                        out.push(
                            Code::Param,
                            default_node.span,
                            format!("param `{}` default: {message}", prop.key),
                            hint,
                        );
                    }
                }
                ParamKind::Bool => {
                    if default_node.bool().is_none() {
                        default_refused = true;
                        let (message, hint) = if default_node.is_null() && live.is_some() {
                            (
                                format!(
                                    "param `{}`: a live param cannot have \"default\": null",
                                    prop.key
                                ),
                                "write \"default\": false or \"default\": true".to_string(),
                            )
                        } else {
                            (
                                format!(
                                    "param `{}` default: expected true or false, found {}",
                                    prop.key,
                                    default_node.what()
                                ),
                                "write true or false".to_string(),
                            )
                        };
                        out.push(Code::Param, default_node.span, message, hint);
                    }
                }
                ParamKind::Choice(_) | ParamKind::File(_) | ParamKind::Through => {}
            }
        }
        // A `default` already reported the syntax error. A through-param does not read `example`.
        if let Some(example) = field("example")
            && default.is_none()
            && !matches!(kind, ParamKind::Through)
            && let Err((message, hint)) = example_value(&prop.key, &kind, example)
        {
            out.push(
                Code::Param,
                example.span,
                format!("param `{}` example: {message}", prop.key),
                hint,
            );
        }
        params.push(ParamDecl {
            name: prop.key.clone(),
            span: prop.key_span,
            kind,
            default,
            default_refused,
            sets,
            sets_refused: false,
            turns_off: None,
            live,
        });
    }
    params
}

/// Why `example` is not a value this param can show. A number is a JSON number, in the
/// param's unit. A scene may still set that number as a string.
fn example_value(name: &str, kind: &ParamKind, node: &Node) -> Result<(), (String, String)> {
    match kind {
        ParamKind::Number { unit, range } => match node.number() {
            Some(_) => crate::params::number(*unit, *range, node)
                .map(|_| ())
                .map_err(|(_, message, hint)| (message, hint)),
            None => Err((
                format!("expected a JSON number, found {}", node.what()),
                "write a JSON number, in this param's unit".into(),
            )),
        },
        ParamKind::Bool => match node.bool() {
            Some(_) => Ok(()),
            None => Err((
                format!("expected true or false, found {}", node.what()),
                "write true or false".into(),
            )),
        },
        ParamKind::Choice(choices) => {
            let names: Vec<&str> = choices.iter().map(|(choice, _)| choice.as_str()).collect();
            match node.str() {
                Some(text) if names.contains(&text) => Ok(()),
                Some(text) => Err((
                    format!("`{text}` is not a choice of `{name}`"),
                    format!("the choices: {}", names.join(", ")),
                )),
                None => Err((
                    format!("expected a choice name, found {}", node.what()),
                    format!("write one of {}", names.join(", ")),
                )),
            }
        }
        ParamKind::File(_) => match node.str() {
            Some(path) if crate::params::catalog_rel(path).is_some() => Ok(()),
            Some(path) => Err((
                format!("`{path}` is outside this part's folder"),
                "name a file in this part's folder".into(),
            )),
            None => Err((
                format!("expected a file path, found {}", node.what()),
                "name a file in this part's folder".into(),
            )),
        },
        ParamKind::Through => Ok(()),
    }
}

/// Why a param's value would reach nothing: it writes no `model` this part has, and no
/// simulated child takes it.
fn reaches_nothing(name: &str, through: bool, part: &Part) -> Option<(String, String)> {
    if !through && part.model.is_some() {
        return None;
    }
    let takers: Vec<&Instance> = part
        .comp
        .parts
        .iter()
        .filter(|child| child.params.iter().any(|p| passed(&p.value) == Some(name)))
        .collect();
    if takers.iter().any(|child| child.not_simulated.is_none()) {
        return None;
    }
    let no_child = format!(
        "no child takes `{name}`; pass it to a child with {{ \"param\": \"{name}\" }}, or remove it"
    );
    Some(match takers.as_slice() {
        [] if through && part.comp.parts.is_empty() => (
            format!("param `{name}` has no unit, choices or file, and this part has no children to pass it to"),
            "give this part a child that takes the param, or give the param a unit, choices or file".into(),
        ),
        [] if through => (
            format!("param `{name}` has no unit, choices or file, and no child of this part takes it, so its value reaches nothing"),
            no_child,
        ),
        [] => (
            format!("param `{name}` writes `model`, but this part has no `model` and no child of this part takes it, so its value reaches nothing"),
            no_child,
        ),
        takers => (
            format!(
                "param `{name}` is passed only to {}, which {} not simulated, so its value reaches nothing",
                takers.iter().map(|c| format!("`{}`", c.name)).collect::<Vec<_>>().join(", "),
                if takers.len() == 1 { "is" } else { "are" }
            ),
            format!("pass `{name}` to a simulated child, or remove it"),
        ),
    })
}

/// Every object a pointer passes through is in `model` and in each value a choice writes
/// around it, or a param turns it on: one inside it with "default": null, one inside an object
/// `model` writes null, or one that writes it. A list is passed by the index of an item it has.
/// Otherwise some value of the param would not take effect.
fn check_sets(part: &mut Part, model: &Node, out: &mut Findings) {
    let model = model.to_value();
    // An object some param leaves off with "default": null stays off until that one gets a
    // value, whatever the defaults beside it.
    let left_off: Vec<String> = (part.params.iter())
        .filter(|decl| decl.off_by_default())
        .flat_map(|decl| decl.pointers())
        .filter_map(|pointer| crate::params::first_null(&model, pointer))
        .collect();
    for decl in &mut part.params {
        if matches!(decl.kind, ParamKind::Number { .. })
            && decl.default.as_ref().is_some_and(|d| !d.is_null())
        {
            decl.turns_off = (decl.sets.as_deref())
                .and_then(|sets| crate::params::first_null(&model, sets))
                .filter(|off| !left_off.contains(off));
        }
    }
    let mut refused = Vec::new();
    for (index, decl) in part.params.iter().enumerate() {
        let problem = decl
            .pointers()
            .into_iter()
            .find_map(|pointer| sets_problem(part, &model, pointer, &decl.name));
        if let Some((problem, hint)) = problem {
            out.push(
                Code::Param,
                decl.span,
                format!("param `{}`: {problem}", decl.name),
                hint,
            );
            refused.push(index);
        }
    }
    for (later, decl) in part.params.iter().enumerate() {
        if refused.contains(&later) {
            continue;
        }
        let clash = part.params[..later]
            .iter()
            .enumerate()
            .filter(|(earlier, _)| !refused.contains(earlier))
            .find_map(|(_, earlier)| clash(earlier, decl));
        if let Some((message, hint)) = clash {
            out.push(Code::Param, decl.span, message, hint);
            refused.push(later);
        }
    }
    for index in refused {
        part.params[index].sets_refused = true;
    }
}

/// Two params that write one field: the same pointer, or one inside the other's value. A
/// param that writes an object, or turns one on as a null default, leaves the fields inside
/// it to other params.
fn clash(earlier: &ParamDecl, later: &ParamDecl) -> Option<(String, String)> {
    let (a, b) = (&earlier.name, &later.name);
    for p in later.pointers() {
        for q in earlier.pointers() {
            if p == q {
                return Some((
                    format!("params `{a}` and `{b}` both write `{p}`"),
                    format!("let one param write `{p}`; remove it from `{b}` or from `{a}`"),
                ));
            }
            let (outer, at, inside, place) = if within(p, q) {
                (earlier, q, p, "inside")
            } else if within(q, p) {
                (later, p, q, "around")
            } else {
                continue;
            };
            if outer.holds_object(at) {
                continue;
            }
            return Some((
                format!("param `{b}` writes `{p}`, {place} `{q}`, which param `{a}` writes"),
                format!(
                    "let one param write `{inside}`, or make `{}` a choice that writes an object or a list at `{at}`, or give it \"default\": null",
                    outer.name
                ),
            ));
        }
    }
    None
}

/// The choice param and arm that wrote a value, or `None` for `model`.
type By<'p> = Option<(&'p ParamDecl, &'p str)>;

/// Where a value comes from, for a message: "in `model`" or "in choice `play`'s `one`".
fn place(by: By<'_>) -> String {
    match by {
        None => "in `model`".into(),
        Some((decl, arm)) => format!("in choice `{}`'s `{arm}`", decl.name),
    }
}

/// A value the object or list at one point on a pointer's way may hold once the params are
/// applied. `None` once the way is off: the objects from there on are made by the param that
/// turns them on.
#[derive(Clone)]
struct Held<'p> {
    value: Option<Value>,
    by: By<'p>,
    /// Who wrote the field the way takes next. A choice that merges an object into the one it
    /// lands on writes only its own fields.
    next_by: By<'p>,
}

/// A choice param that writes a point on a pointer's way, with each arm's writes there by the
/// point's index.
struct Chooser<'p> {
    decl: &'p ParamDecl,
    arms: Vec<(&'p str, Vec<(usize, Value)>)>,
    /// The shallowest point an arm writes, where the walk picks the arm.
    first: usize,
}

impl Chooser<'_> {
    fn writes(&self, arm: usize, at: usize) -> Option<&Value> {
        self.arms[arm]
            .1
            .iter()
            .find(|(point, _)| *point == at)
            .map(|(_, value)| value)
    }
}

/// What the arms picked so far leave for the rest of the way.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Picked<'p> {
    /// The arm each chooser picked, while that arm writes a point further on.
    bound: Vec<(usize, usize)>,
    /// Points further on that a shallower choice's value covers, with that param's name. The
    /// reader drops a default written there, so the covering value shows too.
    covers: Vec<(usize, &'p str)>,
}

impl<'p> Picked<'p> {
    /// Each way the choosers that write point `at` can go from here, with the arm whose write
    /// lands there. Of two params that write it, the first one's lands.
    fn picks(
        &self,
        at: usize,
        way: &[String],
        choosers: &[Chooser<'p>],
    ) -> Vec<(Picked<'p>, Option<(usize, usize)>)> {
        let mut picks = vec![(self.clone(), None)];
        for (c, chooser) in choosers.iter().enumerate() {
            let arms: Vec<usize> = match self.bound.iter().find(|(b, _)| *b == c) {
                Some(&(_, arm)) => vec![arm],
                None if chooser.first == at => (0..chooser.arms.len()).collect(),
                None => continue,
            };
            let mut grown: Vec<(Picked<'p>, Option<(usize, usize)>)> = Vec::new();
            for (from, write) in &picks {
                for &arm in &arms {
                    let mut picked = from.clone();
                    let mut write = *write;
                    picked.bound.retain(|(b, _)| *b != c);
                    if chooser.arms[arm].1.iter().any(|(point, _)| *point > at) {
                        picked.bound.push((c, arm));
                        picked.bound.sort_unstable();
                    }
                    if let Some(value) = chooser.writes(arm, at) {
                        write = write.or(Some((c, arm)));
                        for (k, ahead) in way.iter().enumerate().skip(at + 1) {
                            if matches!(cover(value, &ahead[way[at].len()..]), Cover::Value) {
                                picked.covers.push((k, chooser.decl.name.as_str()));
                            }
                        }
                        picked.covers.sort_unstable();
                        picked.covers.dedup();
                    }
                    let lands = |w: Option<(usize, usize)>| {
                        w.and_then(|(c, arm)| choosers[c].writes(arm, at))
                    };
                    if !grown
                        .iter()
                        .any(|(g, w)| *g == picked && lands(*w) == lands(write))
                    {
                        grown.push((picked, write));
                    }
                }
            }
            picks = grown;
        }
        picks
    }
}

/// Each choice param that writes a point on the pointer's way, and for `name` itself, only
/// the arms that write `pointer`.
fn choosers<'p>(part: &'p Part, pointer: &str, way: &[String], name: &str) -> Vec<Chooser<'p>> {
    part.params
        .iter()
        .filter_map(|decl| {
            let ParamKind::Choice(choices) = &decl.kind else {
                return None;
            };
            let arms: Vec<(&str, Vec<(usize, Value)>)> = choices
                .iter()
                .filter(|(_, sets)| decl.name != name || sets.iter().any(|(p, _)| p == pointer))
                .map(|(arm, sets)| {
                    let writes = sets
                        .iter()
                        .filter_map(|(p, v)| Some((way.iter().position(|w| w == p)?, v.to_value())))
                        .collect();
                    (arm.as_str(), writes)
                })
                .collect();
            let first = arms
                .iter()
                .flat_map(|(_, writes)| writes.iter().map(|(at, _)| *at))
                .min()?;
            Some(Chooser { decl, arms, first })
        })
        .collect()
}

/// Every value each point on the way may hold is checked, for every arm of every choice that
/// writes points on it, applied as the reader applies them: shallowest first, an object
/// merged into the one it lands on, anything else in place of what is there. The pointer is
/// good only when each of them has the way.
fn sets_problem(part: &Part, model: &Value, pointer: &str, name: &str) -> Option<(String, String)> {
    let tokens = match tokens(pointer) {
        Ok(tokens) => tokens,
        Err(problem) => {
            return Some((
                problem,
                "point `sets` at a field of an object in `model`, such as \"/resistance\"".into(),
            ));
        }
    };
    let way: Vec<String> = (1..tokens.len())
        .map(|end| pointer_of(&tokens[..end]))
        .collect();
    let choosers = choosers(part, pointer, &way, name);
    let pointer = pointer_of(&tokens);
    let (last, through) = tokens.split_last().expect("split yields one token");
    let mut states = States::default();
    states.add(
        &Picked::default(),
        Some(toward(model, tokens[0])),
        None,
        None,
    );
    for (i, (token, here)) in through.iter().zip(&way).enumerate() {
        let next = tokens[i + 1];
        let mut reached = States::default();
        for (picked, parents) in &states.groups {
            let mut merges = Vec::new();
            let mut kept = Vec::new();
            for (mut picked, write) in picked.picks(i, &way, &choosers) {
                let covered = picked.covers.iter().any(|&(k, by)| {
                    k == i && write.is_some_and(|(c, _)| choosers[c].decl.name != by)
                });
                picked.covers.retain(|&(k, _)| k > i);
                if let Some((c, arm)) = write {
                    let chooser = &choosers[c];
                    let by = Some((chooser.decl, chooser.arms[arm].0));
                    match chooser.writes(arm, i).expect("the arm writes this point") {
                        Value::Null => {}
                        Value::Object(written) if written.contains_key(next) => {
                            reached.add(&picked, Some(field(written, next)), by, by);
                        }
                        Value::Object(written) => {
                            if !merges.iter().any(|(p, _, _)| *p == picked) {
                                merges.push((picked.clone(), by, written));
                            }
                        }
                        value => reached.add(&picked, Some(value.clone()), by, by),
                    }
                    let droppable = covered && chooser.decl.default.is_some();
                    if !droppable {
                        continue;
                    }
                }
                if !kept.contains(&picked) {
                    kept.push(picked);
                }
            }
            for h in parents {
                let found = h.value.as_ref().map_or(Step::Missing, |v| step(v, token));
                for (picked, by, written) in &merges {
                    match found {
                        Step::Found(Value::Object(base)) => {
                            reached.add(picked, Some(field(base, next)), *by, h.next_by);
                        }
                        _ => reached.add(picked, Some(field(written, next)), *by, *by),
                    }
                }
                if kept.is_empty() {
                    continue;
                }
                let value = match found {
                    Step::Found(value) if value.is_object() || value.is_array() => {
                        Some(toward(value, next))
                    }
                    Step::Found(Value::Null) | Step::Missing if part.opener(here).is_some() => None,
                    found => {
                        return Some(off_the_way(&pointer, &tokens[..i], token, h, found, name));
                    }
                };
                for picked in &kept {
                    reached.add(picked, value.clone(), h.next_by, h.next_by);
                }
            }
        }
        states = reached;
    }
    states
        .groups
        .iter()
        .flat_map(|(_, held)| held)
        .find_map(|h| {
            let value = h.value.as_ref()?;
            match step(value, last) {
                _ if value.is_object() => None,
                Step::Found(_) => None,
                found => Some(off_the_way(&pointer, through, last, h, found, name)),
            }
        })
}

/// The values a point on the way may hold, grouped by what the arms picked so far leave for
/// the rest of the way. The walk branches on the arms once per group, and keeps one of the
/// values that differ only in who wrote them or in fields the way does not read, so its cost
/// follows the arms, not their product.
#[derive(Default)]
struct States<'p> {
    groups: Vec<(Picked<'p>, Vec<Held<'p>>)>,
    index: BTreeMap<Picked<'p>, usize>,
}

impl<'p> States<'p> {
    fn add(&mut self, picked: &Picked<'p>, value: Option<Value>, by: By<'p>, next_by: By<'p>) {
        let at = *self.index.entry(picked.clone()).or_insert_with(|| {
            self.groups.push((picked.clone(), Vec::new()));
            self.groups.len() - 1
        });
        let (_, held) = &mut self.groups[at];
        if !held.iter().any(|h| h.value == value) {
            held.push(Held { value, by, next_by });
        }
    }
}

/// What the way reads on from a value: an object's field `next`, or all of a list or a value
/// with no fields, which a message may show.
fn toward(value: &Value, next: &str) -> Value {
    match value {
        Value::Object(map) => field(map, next),
        value => value.clone(),
    }
}

fn field(map: &Map<String, Value>, next: &str) -> Value {
    Value::Object(
        map.get(next)
            .map(|value| (next.to_string(), value.clone()))
            .into_iter()
            .collect(),
    )
}

/// Why `pointer` cannot go on from `h`, the value at `tokens`, by `token`.
fn off_the_way(
    pointer: &str,
    tokens: &[&str],
    token: &str,
    h: &Held<'_>,
    found: Step<'_>,
    name: &str,
) -> (String, String) {
    let by = match found {
        Step::Found(_) => h.next_by,
        _ => h.by,
    };
    let place = place(by);
    let here = pointer_of(&[tokens, &[token]].concat());
    let (field, state) = match found {
        Step::Found(Value::Null) => (dotted(&here), "is null"),
        Step::Missing => (dotted(&here), "is missing"),
        Step::Found(leaf) => {
            let field = dotted(&here);
            return match by {
                None => (
                    format!("`{pointer}` passes through `{field}`, which is not an object"),
                    "point `sets` at a field of an object in `model`, such as \"/resistance\""
                        .into(),
                ),
                Some(by) => chosen_leaf(pointer, &field, leaf, by, &place),
            };
        }
        found => {
            let Some((decl, arm)) = by else {
                let parent = h.value.as_ref().expect("an off way steps as missing");
                return not_passable(pointer, tokens, token, parent, found)
                    .expect("a step that is not found");
            };
            let field = dotted(&pointer_of(tokens));
            let value = h.value.as_ref().expect("an off way steps as missing");
            let sets = format!(
                "`{pointer}` passes through `{field}`, which choice param `{}` sets to {value} in its choice `{arm}`",
                decl.name
            );
            return match found {
                Step::PastEnd(_) => (
                    sets,
                    format!(
                        "give `{field}` at least {} {place}, or point `sets` at a field every choice of `{}` keeps",
                        items(token.parse::<usize>().map_or(1, |index| index + 1)),
                        decl.name
                    ),
                ),
                Step::NotIndex => (
                    sets,
                    format!(
                        "index an item of `{field}` by number, such as \"{}/0\"",
                        pointer_of(tokens)
                    ),
                ),
                _ => chosen_leaf(pointer, &field, value, (decl, arm), &place),
            };
        }
    };
    (
        format!(
            "`{pointer}` passes through `{field}`, which {state} {place}, and no param turns it on, so this value never takes effect"
        ),
        format!(
            "write `{field}` as an object {place}, or give `{name}` \"default\": null so that setting it turns `{field}` on"
        ),
    )
}

/// A choice writes `field` as a value with no fields, such as `{ "/bounce": 5 }`.
fn chosen_leaf(
    pointer: &str,
    field: &str,
    value: &Value,
    (decl, arm): (&ParamDecl, &str),
    place: &str,
) -> (String, String) {
    (
        format!(
            "`{pointer}` passes through `{field}`, which choice param `{}` sets to {value} in its choice `{arm}`",
            decl.name
        ),
        format!("write `{field}` as an object {place}, or as null to turn it off"),
    )
}

/// "1 item" or "`n` items".
fn items(n: usize) -> String {
    if n == 1 {
        "1 item".into()
    } else {
        format!("{n} items")
    }
}

/// Why a pointer cannot go on from `parent`, the value at `tokens`, by `token`, a step that is
/// neither an object's key nor an item a list has.
fn not_passable(
    pointer: &str,
    tokens: &[&str],
    token: &str,
    parent: &Value,
    found: Step<'_>,
) -> Option<(String, String)> {
    let need = || items(token.parse::<usize>().map_or(1, |index| index + 1));
    let field = dotted(&pointer_of(tokens));
    let shown = if field.is_empty() {
        "model".to_string()
    } else {
        field
    };
    match found {
        Step::Found(_) | Step::Missing => None,
        Step::PastEnd(0) => Some((
            format!("`{pointer}` indexes into `{shown}`, which is an empty list"),
            format!(
                "give `{shown}` at least {} in `model`, or point `sets` at a field `model` has",
                need()
            ),
        )),
        Step::PastEnd(len) => Some((
            format!(
                "`{pointer}` indexes past the end of `{shown}`, which has {}",
                items(len)
            ),
            format!(
                "give `{shown}` at least {} in `model`, or index an item it has, from 0 to {}",
                need(),
                len - 1
            ),
        )),
        Step::NotIndex => Some((
            format!("`{pointer}` names a key in `{shown}`, which is a list"),
            format!(
                "index an item of `{shown}` by number, such as \"{}/0\"",
                pointer_of(tokens)
            ),
        )),
        Step::Leaf => Some((
            format!("`{pointer}` passes through `{shown}`, which is {parent}, not an object"),
            "point `sets` at a field of an object in `model`, such as \"/resistance\"".into(),
        )),
    }
}

fn decode_choices(node: &Node) -> Vec<(String, Vec<(String, Node)>)> {
    node.props()
        .unwrap_or_default()
        .iter()
        .map(|choice| {
            let sets = choice
                .value
                .get("sets")
                .and_then(Node::props)
                .unwrap_or_default();
            (
                choice.key.clone(),
                sets.iter()
                    .map(|s| (s.key.clone(), s.value.clone()))
                    .collect(),
            )
        })
        .collect()
}

/// The engine kinds that replay a list of records. orbe's own tests drive a pin or a bus with
/// one, and no part is one, so a part file cannot name them.
const TEST_KINDS: &[&str] = &["spi_replay", "pulses_replay"];

/// The engine kinds a part file can name in this orbe, the closest in spelling to `word` first.
fn kinds_near(word: &str) -> Vec<&'static str> {
    let mut kinds: Vec<(f64, &str)> = (engine_kinds().iter())
        .map(|&(kind, _, _)| kind)
        .filter(|kind| !TEST_KINDS.contains(kind) && !waits_for_launch(kind))
        .map(|kind| (strsim::jaro_winkler(word, kind), kind))
        .collect();
    kinds.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
    kinds.into_iter().map(|(_, kind)| kind).collect()
}

/// Whether `kind` has not launched, a screen `SCREEN_KINDS` lacks or the classic ESP32, which only
/// a preview build takes.
fn waits_for_launch(kind: &str) -> bool {
    let screen = orbe_engine::display::has_glass(kind) && !SCREEN_KINDS.contains(&kind);
    !preview::OPEN && (screen || kind == "esp32")
}

fn refuse_test_kinds(model: &Node, out: &mut Findings) {
    let named = model.props().unwrap_or_default();
    let nodes = std::iter::once(model).chain(named.iter().map(|prop| &prop.value));
    for kind in nodes.filter_map(|node| node.get("kind")) {
        if kind.str().is_some_and(|name| TEST_KINDS.contains(&name)) {
            out.push(
                Code::EngineModel,
                kind.span,
                format!(
                    "the engine model `{}` is for orbe's own tests, and a part file cannot name it",
                    kind.str().unwrap_or_default()
                ),
                "give the part the engine model of what it is".into(),
            );
        }
    }
}

fn decode_bodies(model: &Node, part: &Part, out: &mut Findings) -> Vec<Body> {
    let Some(props) = model.props() else {
        schema(
            out,
            model,
            "an engine part, or an object of named engine parts",
        );
        return Vec::new();
    };
    if model.get("kind").is_some() {
        return decode_body(None, model, part, out).into_iter().collect();
    }
    let mut bodies = Vec::new();
    for prop in props {
        if !name_ok(
            &prop.key,
            prop.key_span,
            NameKind::Below,
            "engine part",
            out,
        ) {
            continue;
        }
        if let Some(pin) = part
            .pins
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(&prop.key))
        {
            out.push(
                Code::Name,
                prop.key_span,
                format!("engine part `{}` looks like pin `{}`", prop.key, pin.name),
                "name engine parts apart from pins, such as `host_tx` beside `TXD`".into(),
            );
        }
        bodies.extend(decode_body(Some(prop.key.clone()), &prop.value, part, out));
    }
    bodies
}

/// Each value object in an engine part, an object with a `value` and a `unit`, says where its
/// value came from in `source`. The netlist leaves `source` out, so the reader checks it here.
/// `pointer` is where `node` sits in the engine part.
fn check_sources(node: &Node, pointer: &str, out: &mut Findings) {
    if let Some(props) = node.props() {
        if node.get("value").is_some() && node.get("unit").is_some() {
            match node.get("source") {
                Some(source) => shape::check(source, &shape::Shape::Source, Some("source"), out),
                None => {
                    let field = dotted(pointer);
                    out.push(
                        Code::Syntax,
                        node.span,
                        format!("`{field}` needs `source`"),
                        format!("add `source` to `{field}`, such as \"source\": \"user\""),
                    );
                }
            }
        }
        for prop in props {
            check_sources(&prop.value, &format!("{pointer}/{}", prop.key), out);
        }
    } else if let Some(items) = node.items() {
        for (index, item) in items.iter().enumerate() {
            check_sources(item, &format!("{pointer}/{index}"), out);
        }
    }
}

/// A transistor states the most voltage each pair of its pins holds, or `null` where its sheet
/// gives none, so a pair with no limit is one the part's author looked for.
fn check_pair_limits(kind: &str, node: &Node, out: &mut Findings) {
    let ratings = node.get("ratings");
    for limit in pair_limits(kind) {
        let key = limit.key;
        if ratings.is_some_and(|ratings| ratings.get(key).is_some()) {
            continue;
        }
        out.push(
            Code::Syntax,
            ratings.unwrap_or(node).span,
            format!(
                "`ratings` of an engine `{kind}` needs `{key}`, the most voltage its `{}` holds over its `{}`",
                limit.pin, limit.over
            ),
            format!(
                "write the sheet's absolute maximum as a positive number, such as \"{key}\": {{ \"value\": 40, \"unit\": \"V\", \"source\": ... }}, or \"{key}\": null when the sheet gives none"
            ),
        );
    }
}

fn decode_body(name: Option<String>, node: &Node, part: &Part, out: &mut Findings) -> Option<Body> {
    let Some(kind_node) = node.get("kind") else {
        schema(out, node, "an engine part with a `kind`");
        return None;
    };
    let Some(kind) = kind_node.str() else {
        schema(out, kind_node, "an engine kind such as \"resistor\"");
        return None;
    };
    let kinds = engine_kinds();
    // The engine says how many of a kind's pins are required: the first `required` of them.
    let Some(&(_, engine_pins, required)) = kinds.iter().find(|(name, _, _)| *name == kind) else {
        let this = crate::this_orbe();
        let needs = (part.orbe.as_deref())
            .and_then(crate::Version::parse)
            .filter(|needs| *needs > this);
        out.push(
            Code::EngineModel,
            kind_node.span,
            format!("orbe {this} has no engine model `{kind}`"),
            match needs {
                Some(version) => format!("this part needs orbe {version}. install it"),
                None => format!(
                    "the engine models there are, nearest first: {}. a newer orbe may have it",
                    kinds_near(kind).join(", ")
                ),
            },
        );
        return None;
    };
    if waits_for_launch(kind) {
        out.push(
            Code::EngineModel,
            kind_node.span,
            format!("the engine model `{kind}` is not in this orbe yet"),
            "a part in this orbe cannot name it".into(),
        );
        return None;
    }
    // A `ws2812` passes its bits on through `DOUT` only with a `dout` saying how. A part with no
    // `dout` keeps a pin of that name off the chain.
    let no_dout = kind == "ws2812" && node.get("dout").is_none();
    let engine_pins = if no_dout {
        &engine_pins[..required]
    } else {
        engine_pins
    };
    check_sources(node, "", out);
    check_pair_limits(kind, node, out);
    let map = node.get("pins").and_then(Node::props).unwrap_or_default();
    for entry in map {
        if no_dout && entry.key == "DOUT" {
            out.push(
                Code::UnknownPin,
                entry.key_span,
                "the engine's `ws2812` takes `DOUT` only with a `dout`",
                "add the model's `dout`, or remove `DOUT`".into(),
            );
        } else if !engine_pins.contains(&entry.key.as_str()) {
            out.push(
                Code::UnknownPin,
                entry.key_span,
                format!("the engine's `{kind}` has no pin `{}`", entry.key),
                format!("its pins: {}", engine_pins.join(", ")),
            );
        }
    }
    let mut pins = Vec::new();
    for (index, &engine_pin) in engine_pins.iter().enumerate() {
        let (part_pin, span) = match map.iter().find(|e| e.key == engine_pin) {
            Some(entry) => (
                entry.value.str().unwrap_or_default().to_string(),
                entry.value.span,
            ),
            // An optional pin the model does not map sits on the part pin of its name, if any.
            None if index >= required && part.pin(engine_pin).is_none() => continue,
            None => (engine_pin.to_string(), kind_node.span),
        };
        if part.pin(&part_pin).is_none() {
            out.push(
                Code::UnknownPin,
                span,
                format!("engine pin `{engine_pin}` sits on `{part_pin}`, which is not a pin of this part"),
                format!("map it in the model's `pins`; the part's pins: {}", part.pin_list()),);
            continue;
        }
        pins.push((engine_pin, part_pin));
    }
    Some(Body {
        name,
        kind: kind.to_string(),
        pins,
    })
}
