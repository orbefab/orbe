//! The files' model: what a scene or a part file says, decoded from the syntax tree. Each
//! decoder reports what one file alone can show, and keeps going after a finding.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use orbe_engine::netlist::{MIN_GAP_PS, engine_kinds};
use orbe_engine::world::Quantity;

use crate::diagnostic::{Code, Findings, Reported};
use crate::mechanics::{self, Mechanics, Mount};
use crate::name::{NameKind, and_list, did_you_mean, problem};
use crate::params::{Cover, Step, cover, dotted, pointer_of, step, tokens, within};
use crate::preview;
use crate::shape::{self, ParamShape, schema, unknown_key};
use crate::source::{FileId, Sources, Span};
use crate::syntax::{Json, Node, Prop};
use crate::units::{self, Unit};

const SCENE_KEYS: &[&str] = &[
    "format", "$schema", "parts", "wires", "layout", "ground", "nets", "sim", "world", "network",
];
/// Part `format` values this binary reads. A part's `format` covers its `model`, its params and
/// its readings. Format 2 is format 1 plus `"as": "blob"` on a file param. Format 3 is format 2
/// plus `DOUT` on a `ws2812` and a reading `"of": "rgb"`. Format 4 is format 3 plus `"live"` on
/// a number param, `"by"` on a joint, and a capacitor's `ratings` and `series_resistance`.
/// Format 5 is format 4 plus a rating's `basis`, a capacitor's `series_resistance` as
/// `tan_delta` at a `frequency`, a regulator's `ratings.input_voltage`, an op-amp's `ratings`, a
/// BJT's `forward_knee_current`, and a `ws2812`'s `draw`. Format 6 is format 5 plus a
/// resistor's `ratings.voltage`, the operating window of a sounding drive, a reading
/// `"of": "angle"` on an `sg90`, a reading `"of": "screen"` and `view.screen`, and pin voltage
/// `ratings` on `esp32s3`, `ssd1306`, `hd44780_i2c`, `hd44780` and `ws2812`. Format 7 is format 6 plus
/// `steinhart_hart` world curves, a resistor's single-value maximum `ratings.voltage`,
/// `characterized` on a rating, `ratings.reverse_voltage` on `diode` and `led`, `ratings` on
/// `potentiometer`, `switch`, `dht22`, `sg90`, `ne555`, `cst816` and `st77916`,
/// `ratings.supply_min` (and `bmp280`'s `ratings.io_supply_min` and `ratings.temperature`), a
/// composite part's `accepted_warnings`, `start` and `bootloader` on `atmega328p`,
/// `body_diode_forward_voltage` on `nmos` and `pmos`, and `series_resistance` on `voltage_source`.
/// Format 8 is format 7 plus inclusive `min`/`max`, `step`, `bool` params, the `c` prefix,
/// units `m`, `g` and `deg/s`, and multi-body `live` params. Format 9 is format 8 plus an
/// `esp32s3`'s `draw`, `ratings.pin_current`, `ratings.supply_current` and `psram`, and the
/// `detent_knob` model. Format 10 is format 9 plus `mate`. Format 11 is format 10 plus a
/// continuous joint that follows a param the part hands to a child. Format 12 is format 11 plus
/// the `dc_motor` and `st7789` models. Format 13 is format 12 plus the `bme280` and `sh1106`
/// models. Format 14 is format 13 plus the `estimate` source, a value the sheet does not give.
/// `scripts/registry.sh` reads this line from each release tag.
#[cfg(not(feature = "preview"))]
pub const PART_FORMATS: &[u32] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];
/// Part `format` values this binary reads, with the preview gate open.
#[cfg(feature = "preview")]
pub const PART_FORMATS: &[u32] = crate::preview::PART_FORMATS;
/// Scene `format` values this binary reads. Format 2 is format 1 plus `network`. Format 3 adds
/// nothing a scene can use: orbe 0.6.0 reads it and refuses `mate`. Format 4 is format 3 plus a
/// layout entry's `mate`, so orbe 0.6.0 refuses a scene that mates by its format.
#[cfg(not(feature = "preview"))]
pub const SCENE_FORMATS: &[u32] = &[1, 2, 3, 4];
/// Scene `format` values this binary reads, with the preview gate open.
#[cfg(feature = "preview")]
pub const SCENE_FORMATS: &[u32] = crate::preview::SCENE_FORMATS;
/// The oldest part format that declares a connector's `mate`.
const MATE_FORMAT: u32 = 10;
/// The oldest scene format whose layout mates a part with `mate`.
const SCENE_MATE_FORMAT: u32 = 4;
/// The oldest part format whose continuous joint follows a param the part hands to a child.
const HANDED_JOINT_FORMAT: u32 = 11;
/// The oldest part format that has the `dc_motor` and `st7789` models.
const MOTOR_FORMAT: u32 = 12;
/// The oldest part format that has the `bme280` and `sh1106` models.
const BME280_FORMAT: u32 = 13;
/// The oldest part format whose values take the `estimate` source.
const ESTIMATE_FORMAT: u32 = 14;
/// The oldest part format whose file params take `"as": "blob"`.
const BLOB_FORMAT: u32 = 2;
/// The oldest part format whose `ws2812` has `DOUT`, and whose readings take `"of": "rgb"`.
/// An older part's `DOUT` pin stays off the chain, as it did when the engine had none.
const DOUT_FORMAT: u32 = 3;
/// The oldest part format that carries the keys the published 0.2.0 binary refuses. A catalog
/// part that uses one of these says format 4, and that binary asks for a newer orbe.
const FIELD_FORMAT: u32 = 4;
/// The oldest part format that carries the keys orbe 0.2.0 and 0.2.1 refuse, so those binaries
/// ask for a newer orbe.
const BASIS_FORMAT: u32 = 5;
/// The oldest part format whose resistor may rate an operating `voltage`. An older orbe
/// refuses that key, so the part says format 6 and that orbe asks for a newer one.
const VOLTAGE_FORMAT: u32 = 6;
/// The oldest part format that carries `steinhart_hart` world curves, single-value resistor
/// maximum `ratings.voltage`, `characterized` ratings, `diode`/`led` `ratings.reverse_voltage`,
/// `ratings` on `potentiometer`, `switch`, `dht22`, `sg90`, `ne555`, `cst816` and `st77916`,
/// `ratings.supply_min` (and `bmp280`'s `io_supply_min` and `temperature`), `accepted_warnings`,
/// `atmega328p` `start` and `bootloader`, `nmos`/`pmos` `body_diode_forward_voltage`, and
/// `voltage_source` `series_resistance` (refused by orbe 0.3.1).
const RATINGS_FORMAT: u32 = 7;
/// The oldest part format that carries inclusive `min`/`max`, `step`, `bool` params, the `c`
/// prefix, units `m`, `g` and `deg/s`, and multi-body `live` params.
pub(crate) const LIVE_FORMAT: u32 = 8;
/// The oldest part format whose `esp32s3` takes `draw`, `ratings.pin_current`,
/// `ratings.supply_current` and `psram`, and that has the `detent_knob` model.
const DRAW_FORMAT: u32 = 9;
/// The oldest part format whose readings take `"of": "angle"`.
const ANGLE_FORMAT: u32 = 6;
/// The oldest part format whose readings take `"of": "screen"` and whose view takes `screen`.
const SCREEN_FORMAT: u32 = 6;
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
const WIRE_KINDS: &[&str] = &["jumper", "trace", "contact"];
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
    /// The declaring part's `format`, which gates format-specific syntax such as the `c` prefix.
    pub(crate) format: u32,
    pub(crate) kind: ParamKind,
    /// `None` when the param is required.
    pub(crate) default: Option<Node>,
    /// The part file's own check refused `default`, so instances do not report it again.
    pub(crate) default_refused: bool,
    pub(crate) sets: Option<String>,
    /// The part file's own check refused a pointer of this param, so its values never land.
    pub(crate) sets_refused: bool,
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

    /// A param whose default is null is off until it gets a value, and that value turns on
    /// the objects its pointer passes through.
    pub(crate) fn opens(&self) -> bool {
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
}

/// A warning accepted by design on one pin of a composite part's child.
#[derive(Clone, Debug)]
pub(crate) struct AcceptedWarning {
    pub(crate) code: String,
    pub(crate) pin: Ref,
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
    pub(crate) accepted_warnings: Vec<AcceptedWarning>,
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
    /// its files. A part read by path at part format 15 is named by its file's `part`.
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

    /// The param that turns on the object at `off`, such as `/bounce`: one with "default": null
    /// that sets a field inside it, else one that writes the object, or an object or a list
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
) -> Option<u32> {
    let reads = formats
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let Some(node) = root.get("format") else {
        report_format(
            out,
            part,
            Span::start_of(file),
            "the file has no `format`".into(),
            format!("add \"format\": 1; this binary reads format {reads}"),
        );
        return None;
    };
    if let Some(n) = whole_format(node).filter(|n| formats.contains(n)) {
        return Some(n);
    }
    let (message, hint) = format_refusal(node, formats, part, &reads, add);
    report_format(out, part, node.span, message, hint);
    None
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
                crate::name::hint(&reason),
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
    let format = format_ok(file, root, out, SCENE_FORMATS, None, "")?;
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
            "network" => scene.network = crate::network::decode(value, format, out),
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
        (scene.plugs, scene.mates, scene.mounts) =
            decode_layout(layout, &scene.comp, Some(format), out);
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
    let Some(props) = root.props() else {
        schema(out, root, "an object");
        return None;
    };
    let format = format_ok(file, root, out, PART_FORMATS, Some(&label), add)?;
    let mut part = Part {
        file,
        label,
        comp: Comp::default(),
        pins: Vec::new(),
        model: None,
        bodies: Vec::new(),
        params: Vec::new(),
        not_simulated: Vec::new(),
        accepted_warnings: Vec::new(),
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
            mechanics::decode(prop, format, &mut part.mech, out);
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
                decode_names(value, "reading", out);
                check_rgb(value, format, out);
                check_angle(value, format, out);
                check_screen(value, format, out);
                check_text_and_backlight(value, format, out);
            }
            "not_simulated" => part.not_simulated = decode_not_simulated(value, out),
            "accepted_warnings" => {
                if format < RATINGS_FORMAT {
                    out.push(
                        Code::Syntax,
                        prop.key_span,
                        format!(
                            "`accepted_warnings` needs part format {RATINGS_FORMAT}; this file is format {format}"
                        ),
                        format!("set \"format\": {RATINGS_FORMAT} in this part file"),
                    );
                }
                part.accepted_warnings = decode_accepted_warnings(value, out);
            }
            "buy" => crate::buy::check(value, out),
            "joins_only" => part.joins_only = matches!(value.json, Json::Bool(true)),
            "open" => {
                if value.items().is_some() {
                    part.open = decode_open(value, out);
                }
            }
            "holes" => part.holes = Some(decode_holes(value)),
            "mate" => {
                if format < MATE_FORMAT {
                    out.push(
                        Code::Syntax,
                        prop.key_span,
                        format!(
                            "`mate` needs part format {MATE_FORMAT}; this file is format {format}"
                        ),
                        format!("set \"format\": {MATE_FORMAT} in this part file"),
                    );
                }
                part.mate = decode_mate_decl(value, out);
            }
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
        part.params = decode_params(params, &part, format, out);
    }
    if let Some(model) = part.model.clone() {
        part.bodies = decode_bodies(&model, &part, format, out);
        check_sets(&mut part, &model, out);
    }
    check_live(&part, format, out);
    if let Some(joints) = root.get("joints") {
        part.child_joints = check_joints(joints, &part, format, out);
    }
    if let Some(layout) = root.get("layout") {
        decode_layout(layout, &part.comp, None, out);
    }
    check_own_names(root, out);
    if preview::OPEN {
        mechanics::check_names(root, &part.mech, out);
    }
    if let (Some(holes), Some(node)) = (&part.holes, root.get("holes")) {
        check_holes(holes, node, &part, out);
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
    if let Some(node) = root.get("accepted_warnings")
        && part.comp.parts.is_empty()
        && !part.accepted_warnings.is_empty()
    {
        out.push(
            Code::Syntax,
            node.span,
            "`accepted_warnings` is only for a composite part with `parts`",
            "remove `accepted_warnings` from a leaf part".into(),
        );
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
    if preview::OPEN
        && format >= mechanics::PART_FORMAT
        && !is_id(&part.label)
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
        name_ok(&prop.key, prop.key_span, NameKind::Name, "part name", out);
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

/// The finding for a `type` that names `text`, `@<registry>/<id>`, at `span`.
pub(crate) fn refuse_registry_type(text: &str, span: Span, out: &mut Findings) {
    let id = registry_ref(text).flatten();
    refuse_registry_ref(id, span, out, |id| format!("\"type\": \"{id}\""));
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
        if let Some(hint) = elements.get(2) {
            decode_wire_hint(hint, out);
        }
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
        });
    }
    wires
}

fn decode_wire_hint(hint: &Node, out: &mut Findings) {
    let Some(props) = hint.props() else {
        out.push(
            Code::Wires,
            hint.span,
            format!("a wire's hint is an object, found {}", hint.what()),
            "such as { \"kind\": \"trace\" }".into(),
        );
        return;
    };
    for prop in props {
        match prop.key.as_str() {
            "kind" => match prop.value.str() {
                Some(kind) if WIRE_KINDS.contains(&kind) => {}
                Some(kind) => out.push(
                    Code::Wires,
                    prop.value.span,
                    format!("`{kind}` is not a wire kind"),
                    format!(
                        "{}the kinds are jumper, trace and contact",
                        did_you_mean(kind, WIRE_KINDS.iter().copied(), "")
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
            key => out.push(
                Code::Wires,
                prop.key_span,
                format!("a wire's hint has no key `{key}`"),
                format!(
                    "{}its keys are kind and color",
                    did_you_mean(key, ["kind", "color"], "")
                ),
            ),
        }
    }
}

/// Checks every placement, and returns the scene's plugs, mates and mounts. Only a scene plugs,
/// mates or mounts a part, so `scene` is the scene's format, or `None` for a part's layout.
fn decode_layout(
    node: &Node,
    comp: &Comp,
    scene: Option<u32>,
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
        (Some(_), true) => &["at", "rotate", "on", "mate", "mount"],
        (Some(_), false) => &["at", "rotate", "on", "mate"],
        (None, _) => &["at", "rotate"],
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
                ("on", Some(_)) if mated || mounted => {}
                ("on", Some(_)) => {
                    if let Some(plug) = decode_on(&prop.key, &prop.value, field, out) {
                        plugs.push(plug);
                    }
                }
                ("on", None) => out.push(
                    Code::Layout,
                    field.key_span,
                    "only a scene's layout plugs a part in with `on`",
                    "place a part's child with `at` and `rotate`".into(),
                ),
                // `mount` reports a part that also has `mate`.
                ("mate", Some(_)) if mounted => {}
                ("mate", Some(format)) => {
                    if let Some(mate) = decode_mate(&prop.key, &prop.value, field, format, out) {
                        mates.push(mate);
                    }
                }
                ("mate", None) => out.push(
                    Code::Layout,
                    field.key_span,
                    "only a scene's layout mates a part with `mate`",
                    "place a part's child with `at` and `rotate`".into(),
                ),
                ("mount", Some(format)) if preview::OPEN => {
                    let mount = mechanics::decode_mount(&prop.key, &prop.value, field, format, out);
                    mounts.extend(mount);
                }
                ("mount", None) if preview::OPEN => out.push(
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
fn decode_mate(
    name: &str,
    placement: &Node,
    mate: &Prop,
    format: u32,
    out: &mut Findings,
) -> Option<Mate> {
    if format < SCENE_MATE_FORMAT {
        out.push(
            Code::Layout,
            mate.key_span,
            format!("`mate` needs scene format {SCENE_MATE_FORMAT}; this scene is format {format}"),
            format!("set \"format\": {SCENE_MATE_FORMAT} at the top of the scene"),
        );
        return None;
    }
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

fn decode_nets(node: &Node, out: &mut Findings) -> Vec<(String, Span, Ref)> {
    let Some(props) = node.props() else {
        schema(out, node, "an object of net names to pin refs");
        return Vec::new();
    };
    let mut nets = Vec::new();
    for prop in props {
        if name_ok(&prop.key, prop.key_span, NameKind::Name, "net name", out)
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
                    (Some(text), _) => units::parse(text, Unit::Second, 12, 1),
                    (None, Some(seconds)) => {
                        units::parse(&seconds.to_string(), Unit::Second, 12, 1)
                    }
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
        Some(text) => units::parse(text, Unit::Second, 12, 1),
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
fn check_live(part: &Part, format: u32, out: &mut Findings) {
    for decl in &part.params {
        let Some(span) = decl.live else { continue };
        let missing_bounds = match &decl.kind {
            ParamKind::Number { range, .. } => {
                let unbounded = !range.has_lower() && !range.has_upper();
                let stepped = format >= LIVE_FORMAT && range.step.is_some() && unbounded;
                !stepped && (!range.has_lower() || !range.has_upper())
            }
            ParamKind::Bool => false,
            _ => continue,
        };
        let problem = if missing_bounds {
            let (msg, hint) = if format < LIVE_FORMAT {
                (
                    "a live param needs `min_exclusive` and `max_exclusive`, the range `set` and a page's slider take",
                    "add both bounds, or remove \"live\": true",
                )
            } else {
                (
                    "a live param needs both a lower bound (`min` or `min_exclusive`) and an upper bound (`max` or `max_exclusive`), the range `set` and a page's slider take, or a `step` and neither bound, which a page steps with - and +",
                    "add both bounds, give it a `step` and no bounds, or remove \"live\": true",
                )
            };
            Some((msg.to_string(), hint.to_string()))
        } else {
            check_live_target(part, decl, format)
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

fn check_live_target(part: &Part, decl: &ParamDecl, format: u32) -> Option<(String, String)> {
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
            if format < LIVE_FORMAT {
                return Some((
                    format!(
                        "a live param on a multi-part `model` is allowed only in part format {LIVE_FORMAT}; this file is format {format}"
                    ),
                    format!("set \"format\": {LIVE_FORMAT} in this part file"),
                ));
            }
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
/// with no ends, so its param needs no bounds, and it is a part format 8 key on a joint that
/// turns. A joint that turns has its `range` in degrees. From part format 8 a composite part's
/// joint may follow a child's param and move a child's node. From part format 11 a continuous
/// joint may follow a param the part hands to a child, which stands for that child's param. Returns those
/// joints that follow a child's param, whose bounds the loader checks once it has read the child.
fn check_joints(joints: &Node, part: &Part, format: u32, out: &mut Findings) -> Vec<ChildJoint> {
    let mut child_joints = Vec::new();
    for joint in joints.props().unwrap_or_default() {
        let continuous = joint.value.get("continuous");
        if let Some(flag) = continuous {
            if format < LIVE_FORMAT {
                out.push(
                    Code::Param,
                    flag.span,
                    format!(
                        "joint `{}` takes \"continuous\" only in part format {LIVE_FORMAT}; this file is format {format}",
                        joint.key
                    ),
                    format!("set \"format\": {LIVE_FORMAT} in this part file"),
                );
            } else if joint.value.get("turn").is_none() {
                out.push(
                    Code::Param,
                    flag.span,
                    format!("joint `{}` is continuous, so it turns", joint.key),
                    "give it a \"turn\" axis, or remove \"continuous\"".into(),
                );
            }
        }
        let continuous = continuous.and_then(Node::bool) == Some(true);
        let by = joint.value.get("by");
        let node = joint.value.get("node");
        // A composite part's joint may follow a child's param, as "x.position", and turn or
        // slide a child's node, as "sw/plunger", one level down.
        let named = [
            by.and_then(|by| Some((by, by.str()?.split_once('.')?, "param", '.'))),
            node.and_then(|node| Some((node, node.str()?.split_once('/')?, "node", '/'))),
        ];
        let mut child_ok = true;
        for (written, (child, inner), what, sep) in named.into_iter().flatten() {
            let problem = if format < LIVE_FORMAT {
                Some((
                    format!(
                        "joint `{}` names a child's {what} only in part format {LIVE_FORMAT}; this file is format {format}",
                        joint.key
                    ),
                    format!("set \"format\": {LIVE_FORMAT} in this part file"),
                ))
            } else if inner.is_empty() || inner.contains(['.', '/']) {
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
                span: by.span,
            });
        }
        if format < FIELD_FORMAT
            && let Some(by) = joint
                .value
                .props()
                .and_then(|props| props.iter().find(|prop| prop.key == "by"))
        {
            out.push(
                Code::Param,
                by.key_span,
                format!(
                    "joint `{}` takes \"by\" only in part format {FIELD_FORMAT}; this file is format {format}",
                    joint.key
                ),
                format!("set \"format\": {FIELD_FORMAT} in this part file"),
            );
        }
        if let Some(by) = joint.value.get("by")
            && let Some(name) = by.str()
            && let Some(decl) = part.param(name)
            && matches!(decl.kind, ParamKind::Through)
            && continuous
        {
            if format < HANDED_JOINT_FORMAT {
                out.push(
                    Code::Param,
                    by.span,
                    format!(
                        "joint `{}` follows `{name}`, a param this part hands to a child, only in part format {HANDED_JOINT_FORMAT}; this file is format {format}",
                        joint.key
                    ),
                    format!("set \"format\": {HANDED_JOINT_FORMAT} in this part file"),
                );
                continue;
            }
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
                let message = if format < LIVE_FORMAT {
                    format!(
                        "joint `{}` follows param `{name}`, which is not a number with `min_exclusive` and `max_exclusive`",
                        joint.key
                    )
                } else {
                    format!(
                        "joint `{}` follows param `{name}`, which is not a bounded number",
                        joint.key
                    )
                };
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

/// A reading `"of": "angle"` is a part format 6 reading.
fn check_angle(readings: &Node, format: u32, out: &mut Findings) {
    if format >= ANGLE_FORMAT {
        return;
    }
    for prop in readings.props().unwrap_or_default() {
        if let Some(of) = prop.value.get("of").filter(|of| of.str() == Some("angle")) {
            out.push(
                Code::Syntax,
                of.span,
                format!("reading `{}` takes \"of\": \"angle\" only in part format {ANGLE_FORMAT}; this file is format {format}", prop.key),
                format!("set \"format\": {ANGLE_FORMAT} in this part file"),
            );
        }
    }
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

/// A reading `"of": "rgb"` is a part format 3 reading.
fn check_rgb(readings: &Node, format: u32, out: &mut Findings) {
    if format >= DOUT_FORMAT {
        return;
    }
    for prop in readings.props().unwrap_or_default() {
        if let Some(of) = prop.value.get("of").filter(|of| of.str() == Some("rgb")) {
            out.push(
                Code::Syntax,
                of.span,
                format!("reading `{}` takes \"of\": \"rgb\" only in part format {DOUT_FORMAT}; this file is format {format}", prop.key),
                format!("set \"format\": {DOUT_FORMAT} in this part file"),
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

/// A reading `"of": "screen"` is a part format 6 reading.
fn check_screen(readings: &Node, format: u32, out: &mut Findings) {
    if format >= SCREEN_FORMAT {
        return;
    }
    for (key, of) in screen_readings(readings) {
        out.push(
            Code::Syntax,
            of.span,
            format!("reading `{key}` takes \"of\": \"screen\" only in part format {SCREEN_FORMAT}; this file is format {format}"),
            format!("set \"format\": {SCREEN_FORMAT} in this part file"),
        );
    }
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

/// A reading `"of": "text"` or `"of": "backlight"` is a part format 6 reading.
fn check_text_and_backlight(readings: &Node, format: u32, out: &mut Findings) {
    if format >= SCREEN_FORMAT {
        return;
    }
    for prop in readings.props().unwrap_or_default() {
        let Some(of) = prop.value.get("of") else {
            continue;
        };
        let Some(kind) = of.str().filter(|s| matches!(*s, "text" | "backlight")) else {
            continue;
        };
        out.push(
            Code::Syntax,
            of.span,
            format!(
                "reading `{}` takes \"of\": \"{kind}\" only in part format {SCREEN_FORMAT}; this file is format {format}",
                prop.key
            ),
            format!("set \"format\": {SCREEN_FORMAT} in this part file"),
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

fn decode_names(node: &Node, what: &str, out: &mut Findings) {
    for prop in node.props().unwrap_or_default() {
        name_ok(&prop.key, prop.key_span, NameKind::Name, what, out);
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

/// Warnings accepted by design on child pins of a composite part. No wildcards.
fn decode_accepted_warnings(node: &Node, out: &mut Findings) -> Vec<AcceptedWarning> {
    let Some(items) = node.items() else {
        return Vec::new();
    };
    if items.is_empty() {
        out.push(
            Code::Syntax,
            node.span,
            "`accepted_warnings` is empty",
            "leave `accepted_warnings` out, or name a warning this board accepts".into(),
        );
        return Vec::new();
    }
    let mut entries = Vec::new();
    for item in items {
        let Some(_) = item.props() else { continue };
        for req in ["code", "pin", "why"] {
            if item.get(req).is_none() {
                out.push(
                    Code::Syntax,
                    item.span,
                    format!("an accepted_warnings entry has no `{req}`"),
                    "each entry needs `code`, `pin` and `why`".into(),
                );
            }
        }
        let (Some(code_node), Some(pin_node), Some(why_node)) =
            (item.get("code"), item.get("pin"), item.get("why"))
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
        if why.trim().is_empty() {
            out.push(
                Code::Syntax,
                why_node.span,
                "`why` is empty",
                "state the board-design reason for accepting this warning".into(),
            );
            continue;
        }
        if pin_str.contains('*') {
            out.push(
                Code::Syntax,
                pin_node.span,
                format!("`{pin_str}` uses a wildcard; name one child pin"),
                "name one child pin, such as \"led.VDD\"".into(),
            );
            continue;
        }
        let Some(pin) = decode_ref(pin_node, out) else {
            continue;
        };
        if pin.segs.len() < 2 {
            out.push(
                Code::Syntax,
                pin_node.span,
                format!("`{pin_str}` does not name a child part's pin"),
                "write `<child>.<pin>`, such as \"led.VDD\"".into(),
            );
            continue;
        }
        entries.push(AcceptedWarning {
            code: code.to_string(),
            pin,
            span: pin_node.span,
        });
    }
    entries
}

/// The part's params. `shape` reports an unknown key or a value of the wrong type, so a field
/// written with the wrong type is left out here without a second finding.
fn decode_params(node: &Node, part: &Part, format: u32, out: &mut Findings) -> Vec<ParamDecl> {
    let mut params = Vec::new();
    for prop in node.props().unwrap_or_default() {
        if prop.key == "type" || prop.key == "not_simulated" {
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
        name_ok(&prop.key, prop.key_span, NameKind::Name, "param", out);
        if prop.value.props().is_none() {
            continue;
        }
        if format < FIELD_FORMAT
            && let Some(live) = prop
                .value
                .props()
                .and_then(|props| props.iter().find(|entry| entry.key == "live"))
        {
            out.push(
                Code::Param,
                live.key_span,
                format!(
                    "param `{}` takes \"live\" only in part format {FIELD_FORMAT}; this file is format {format}",
                    prop.key
                ),
                format!("set \"format\": {FIELD_FORMAT} in this part file"),
            );
        }
        if format < LIVE_FORMAT
            && let Some(entries) = prop.value.props()
        {
            for entry in entries {
                if matches!(entry.key.as_str(), "min" | "max" | "step" | "bool") {
                    out.push(
                        Code::Param,
                        entry.key_span,
                        format!(
                            "param `{}` takes \"{}\" only in part format {LIVE_FORMAT}; this file is format {format}",
                            prop.key, entry.key
                        ),
                        format!("set \"format\": {LIVE_FORMAT} in this part file"),
                    );
                }
            }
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
                Some((node, Some("blob"))) => {
                    if format < BLOB_FORMAT {
                        // The param stays declared, so a scene that sets it says nothing more.
                        let message = format!(
                            "file param `{}` takes \"as\": \"blob\" only in part format {BLOB_FORMAT}; this file is format {format}",
                            prop.key
                        );
                        let hint = format!("set \"format\": {BLOB_FORMAT} in this part file");
                        out.push(Code::Param, node.span, message, hint);
                    }
                    ParamKind::File(FileAs::Blob)
                }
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
                if format < parsed.min_format() {
                    out.push(
                        Code::Param,
                        unit.span,
                        format!(
                            "param `{}` takes unit \"{text}\" only in part format {}; this file is format {format}",
                            prop.key,
                            parsed.min_format()
                        ),
                        format!("set \"format\": {} in this part file", parsed.min_format()),
                    );
                }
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
        if format < LIVE_FORMAT
            && let ParamKind::Number { unit, .. } = kind
        {
            for key in ["default", "example"] {
                if let Some(node) = field(key)
                    && let Some(text) = node.str()
                    && units::uses_centi_prefix(text, unit)
                {
                    if key == "default" {
                        default_refused = true;
                    }
                    out.push(
                        Code::Param,
                        node.span,
                        format!(
                            "param `{}` uses the `c` prefix only in part format {LIVE_FORMAT}; this file is format {format}",
                            prop.key
                        ),
                        format!("set \"format\": {LIVE_FORMAT} in this part file"),
                    );
                }
            }
        }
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
                            crate::params::number(*unit, *range, format, default_node)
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
            && let Err((message, hint)) = example_value(&prop.key, &kind, format, example)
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
            format,
            kind,
            default,
            default_refused,
            sets,
            sets_refused: false,
            live,
        });
    }
    params
}

/// Why `example` is not a value this param can show. A number is a JSON number, in the
/// param's unit. A scene may still set that number as a string.
fn example_value(
    name: &str,
    kind: &ParamKind,
    format: u32,
    node: &Node,
) -> Result<(), (String, String)> {
    match kind {
        ParamKind::Number { unit, range } => match node.number() {
            Some(_) => crate::params::number(*unit, *range, format, node)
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
/// around it, or a param turns it on: one with "default": null inside it, or one that writes
/// it. A list is passed by the index of an item it has. Otherwise some value of the param
/// would not take effect.
fn check_sets(part: &mut Part, model: &Node, out: &mut Findings) {
    let model = model.to_value();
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

fn decode_bodies(model: &Node, part: &Part, format: u32, out: &mut Findings) -> Vec<Body> {
    let Some(props) = model.props() else {
        schema(
            out,
            model,
            "an engine part, or an object of named engine parts",
        );
        return Vec::new();
    };
    if model.get("kind").is_some() {
        return decode_body(None, model, part, format, out)
            .into_iter()
            .collect();
    }
    let mut bodies = Vec::new();
    for prop in props {
        if !name_ok(&prop.key, prop.key_span, NameKind::Name, "engine part", out) {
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
        bodies.extend(decode_body(
            Some(prop.key.clone()),
            &prop.value,
            part,
            format,
            out,
        ));
    }
    bodies
}

/// Each value object in an engine part, an object with a `value` and a `unit`, says where its
/// value came from in `source`. The netlist leaves `source` out, so the reader checks it here.
/// `pointer` is where `node` sits in the engine part.
/// `the engine's `kind` takes `key` only in part format `needs``.
fn gate(out: &mut Findings, kind: &str, key: &str, span: Span, needs: u32, format: u32) {
    out.push(
        Code::Syntax,
        span,
        format!(
            "the engine's `{kind}` takes `{key}` only in part format {needs}; this file is format {format}"
        ),
        format!("set \"format\": {needs} in this part file"),
    );
}

/// The keys [`BASIS_FORMAT`] adds to an engine model: `basis` on any rating, and the fields
/// below on their kinds. A dotted key is a field of an object.
fn basis_gate(node: &Node, kind: &str, format: u32, out: &mut Findings) {
    let gated: &[&str] = match kind {
        "ws2812" => &["draw", "min_supply"],
        "linear_regulator" => &["ratings.input_voltage"],
        "op_amp" => &["ratings"],
        "npn" | "pnp" => &["forward_knee_current"],
        "capacitor" => &["series_resistance.tan_delta", "series_resistance.frequency"],
        _ => &[],
    };
    for key in gated {
        let (parent, field) = key.rsplit_once('.').unwrap_or(("", key));
        let holder = if parent.is_empty() {
            Some(node)
        } else {
            node.get(parent)
        };
        if let Some(prop) = holder
            .and_then(Node::props)
            .unwrap_or_default()
            .iter()
            .find(|prop| prop.key == *field)
        {
            gate(out, kind, key, prop.key_span, BASIS_FORMAT, format);
        }
    }
    let ratings = node
        .get("ratings")
        .and_then(Node::props)
        .unwrap_or_default();
    for rating in ratings {
        if let Some(prop) = rating
            .value
            .props()
            .unwrap_or_default()
            .iter()
            .find(|prop| prop.key == "basis")
        {
            let key = format!("ratings.{}.basis", rating.key);
            gate(out, kind, &key, prop.key_span, BASIS_FORMAT, format);
        }
    }
}

fn check_sources(node: &Node, pointer: &str, format: u32, out: &mut Findings) {
    if let Some(props) = node.props() {
        if node.get("value").is_some() && node.get("unit").is_some() {
            match node.get("source") {
                Some(source) if format < ESTIMATE_FORMAT && source.get("estimate").is_some() => {
                    out.push(
                        Code::Syntax,
                        source.span,
                        format!(
                            "the `estimate` source needs part format {ESTIMATE_FORMAT}; this file is format {format}"
                        ),
                        format!("set \"format\": {ESTIMATE_FORMAT} in this part file"),
                    );
                }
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
            check_sources(&prop.value, &format!("{pointer}/{}", prop.key), format, out);
        }
    } else if let Some(items) = node.items() {
        for (index, item) in items.iter().enumerate() {
            check_sources(item, &format!("{pointer}/{index}"), format, out);
        }
    }
}

fn decode_body(
    name: Option<String>,
    node: &Node,
    part: &Part,
    format: u32,
    out: &mut Findings,
) -> Option<Body> {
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
        let need = match &part.orbe {
            Some(version) => format!("it needs orbe {version}"),
            None => "a newer orbe is needed".to_string(),
        };
        out.push(
            Code::EngineModel,
            kind_node.span,
            format!(
                "parts/{}/part.jsonc names the engine model \"{kind}\", which orbe {} does not have. {need}",
                part.label,
                env!("CARGO_PKG_VERSION")
            ),
            match &part.orbe {
                Some(version) => format!("install orbe {version}"),
                None => "install a newer orbe".into(),
            },
        );
        return None;
    };
    if !preview::OPEN && orbe_engine::display::has_glass(kind) && !SCREEN_KINDS.contains(&kind) {
        out.push(
            Code::EngineModel,
            kind_node.span,
            format!("the engine model `{kind}` is not in this orbe yet"),
            "a part in this orbe cannot name it".into(),
        );
        return None;
    }
    if format < FIELD_FORMAT {
        let gated: &[&str] = match kind {
            "capacitor" => &["ratings", "series_resistance"],
            _ => &[],
        };
        for prop in node.props().unwrap_or_default() {
            if gated.contains(&prop.key.as_str()) {
                gate(out, kind, &prop.key, prop.key_span, FIELD_FORMAT, format);
            }
        }
    }
    if format < BASIS_FORMAT {
        basis_gate(node, kind, format, out);
    }
    if format < VOLTAGE_FORMAT {
        if kind == "resistor"
            && let Some(prop) = node
                .get("ratings")
                .and_then(Node::props)
                .unwrap_or_default()
                .iter()
                .find(|prop| {
                    prop.key == "voltage"
                        && !prop.value.is_null()
                        && prop.value.get("value").is_none()
                })
        {
            gate(
                out,
                kind,
                "ratings.voltage",
                prop.key_span,
                VOLTAGE_FORMAT,
                format,
            );
        }
        if matches!(
            kind,
            "esp32s3" | "ssd1306" | "hd44780_i2c" | "hd44780" | "ws2812"
        ) && let Some(prop) = node
            .props()
            .unwrap_or_default()
            .iter()
            .find(|prop| prop.key == "ratings")
        {
            gate(out, kind, "ratings", prop.key_span, VOLTAGE_FORMAT, format);
        }
    }
    if format < RATINGS_FORMAT {
        if kind == "resistor"
            && let Some(prop) = node
                .get("ratings")
                .and_then(Node::props)
                .unwrap_or_default()
                .iter()
                .find(|prop| prop.key == "voltage" && prop.value.get("value").is_some())
        {
            gate(
                out,
                kind,
                "ratings.voltage",
                prop.key_span,
                RATINGS_FORMAT,
                format,
            );
        }
        if kind == "resistor"
            && let Some(curve) = node.get("resistance").and_then(|r| r.get("curve"))
            && let Some(prop) = curve.props().unwrap_or_default().iter().find(|prop| {
                prop.key == "kind" && matches!(prop.value.str(), Some("steinhart_hart" | "step"))
            })
        {
            let curve_kind = prop.value.str().unwrap_or("steinhart_hart");
            gate(
                out,
                kind,
                &format!("resistance.curve.{curve_kind}"),
                prop.value.span,
                RATINGS_FORMAT,
                format,
            );
        }
        if matches!(kind, "diode" | "led")
            && let Some(prop) = node
                .get("ratings")
                .and_then(Node::props)
                .unwrap_or_default()
                .iter()
                .find(|prop| prop.key == "reverse_voltage")
        {
            gate(
                out,
                kind,
                "ratings.reverse_voltage",
                prop.key_span,
                RATINGS_FORMAT,
                format,
            );
        }
        if matches!(
            kind,
            "potentiometer" | "switch" | "dht22" | "sg90" | "ne555" | "cst816" | "st77916"
        ) && let Some(prop) = node
            .props()
            .unwrap_or_default()
            .iter()
            .find(|prop| prop.key == "ratings")
        {
            gate(out, kind, "ratings", prop.key_span, RATINGS_FORMAT, format);
        }
        if matches!(
            kind,
            "atmega328p"
                | "esp32s3"
                | "bmp280"
                | "bme280"
                | "ssd1306"
                | "hd44780_i2c"
                | "hc595"
                | "ws2812"
                | "op_amp"
                | "max7219"
                | "analog_temp_sensor"
        ) && let Some(ratings) = node.get("ratings").and_then(Node::props)
        {
            for key in ["supply_min", "io_supply_min", "temperature"] {
                if matches!(key, "io_supply_min" | "temperature")
                    && !matches!(kind, "bmp280" | "bme280")
                {
                    continue;
                }
                if let Some(prop) = ratings.iter().find(|prop| prop.key == key) {
                    gate(
                        out,
                        kind,
                        &format!("ratings.{key}"),
                        prop.key_span,
                        RATINGS_FORMAT,
                        format,
                    );
                }
            }
        }
        if kind == "atmega328p" {
            for prop in node.props().unwrap_or_default() {
                if matches!(prop.key.as_str(), "start" | "bootloader") {
                    gate(out, kind, &prop.key, prop.key_span, RATINGS_FORMAT, format);
                }
            }
        }
        if matches!(kind, "nmos" | "pmos")
            && let Some(prop) = node
                .props()
                .unwrap_or_default()
                .iter()
                .find(|prop| prop.key == "body_diode_forward_voltage")
        {
            gate(
                out,
                kind,
                "body_diode_forward_voltage",
                prop.key_span,
                RATINGS_FORMAT,
                format,
            );
        }
        if kind == "voltage_source"
            && let Some(prop) = node
                .props()
                .unwrap_or_default()
                .iter()
                .find(|prop| prop.key == "series_resistance")
        {
            gate(
                out,
                kind,
                "series_resistance",
                prop.key_span,
                RATINGS_FORMAT,
                format,
            );
        }
        let ratings = node
            .get("ratings")
            .and_then(Node::props)
            .unwrap_or_default();
        for rating in ratings {
            if let Some(prop) = rating
                .value
                .props()
                .unwrap_or_default()
                .iter()
                .find(|prop| prop.key == "characterized")
            {
                let key = format!("ratings.{}.characterized", rating.key);
                gate(out, kind, &key, prop.key_span, RATINGS_FORMAT, format);
            }
        }
    }
    if format < MOTOR_FORMAT && matches!(kind, "dc_motor" | "st7789") {
        out.push(
            Code::Syntax,
            kind_node.span,
            format!("the engine model `{kind}` needs part format {MOTOR_FORMAT}; this file is format {format}"),
            format!("set \"format\": {MOTOR_FORMAT} in this part file"),
        );
    }
    if format < BME280_FORMAT && matches!(kind, "bme280" | "sh1106") {
        out.push(
            Code::Syntax,
            kind_node.span,
            format!("the engine model `{kind}` needs part format {BME280_FORMAT}; this file is format {format}"),
            format!("set \"format\": {BME280_FORMAT} in this part file"),
        );
    }
    if format < DRAW_FORMAT && kind == "detent_knob" {
        out.push(
            Code::Syntax,
            kind_node.span,
            format!("the engine model `{kind}` needs part format {DRAW_FORMAT}; this file is format {format}"),
            format!("set \"format\": {DRAW_FORMAT} in this part file"),
        );
    }
    if format < DRAW_FORMAT && kind == "esp32s3" {
        for prop in node
            .props()
            .unwrap_or_default()
            .iter()
            .filter(|prop| matches!(prop.key.as_str(), "draw" | "psram"))
        {
            gate(out, kind, &prop.key, prop.key_span, DRAW_FORMAT, format);
        }
        let ratings = node
            .get("ratings")
            .and_then(Node::props)
            .unwrap_or_default();
        for prop in ratings
            .iter()
            .filter(|prop| matches!(prop.key.as_str(), "pin_current" | "supply_current"))
        {
            let key = format!("ratings.{}", prop.key);
            gate(out, kind, &key, prop.key_span, DRAW_FORMAT, format);
        }
    }
    let before_dout = kind == "ws2812" && format < DOUT_FORMAT;
    let engine_pins = if before_dout {
        &engine_pins[..required]
    } else {
        engine_pins
    };
    check_sources(node, "", format, out);
    let map = node.get("pins").and_then(Node::props).unwrap_or_default();
    for entry in map {
        if before_dout && entry.key == "DOUT" {
            out.push(
                Code::UnknownPin,
                entry.key_span,
                format!("the engine's `ws2812` takes `DOUT` only in part format {DOUT_FORMAT}; this file is format {format}"),
                format!("set \"format\": {DOUT_FORMAT} in this part file"),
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
