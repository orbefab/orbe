//! What a viewer sees of a session: one `scene` message per `open`, and the circuit at `now`,
//! which a `frame` message shows. A sample reads the probe, the levels and the switch edges only,
//! so it never lands a step, and a run gives the same result with a viewer or without one.

#[cfg(debug_assertions)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use orbe_engine::display::Panel;
use orbe_engine::world::Quantity;
use orbe_engine::{Followed, Status};
use serde::Serialize;
use serde_json::Value;

use super::{Live, Open, Progress, read_probe};
use crate::built::Course;
use crate::currents::{Link, links};
use crate::reply::{Code, Diagnostic, Error, Level};
use crate::target::{
    QUANTITIES, Ref, angle_reading, one_engine, rgb_reading, screen_reading, touch_engine,
};
use crate::viewer;

#[cfg(debug_assertions)]
thread_local! {
    static SCENES: Cell<usize> = const { Cell::new(0) };
}

/// How many `scene` messages this thread has built. A test reads it to hold that a run with no
/// viewer builds none, since each places every part and reads its model.
#[cfg(debug_assertions)]
#[doc(hidden)]
pub fn scenes_built() -> usize {
    SCENES.with(Cell::get)
}

/// The refs each frame array follows, in order.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Channels {
    #[cfg_attr(test, schemars(with = "Vec<crate::Ref>"))]
    pub pins: Vec<String>,
    #[cfg_attr(test, schemars(with = "Vec<crate::Ref>"))]
    pub leds: Vec<String>,
    #[cfg_attr(test, schemars(with = "Vec<crate::Ref>"))]
    pub switches: Vec<String>,
    /// Each addressable LED part, by its reading `"of": "rgb"`.
    #[cfg_attr(test, schemars(with = "Vec<crate::Ref>"))]
    pub pixels: Vec<String>,
    /// Each servo, by its reading `"of": "angle"`. A frame's `horn_deg` follows this.
    #[cfg_attr(test, schemars(with = "Vec<crate::Ref>"))]
    pub horns: Vec<String>,
    /// Each screen part, by its reading `"of": "screen"`. Absent when the scene has none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, schemars(with = "Vec<crate::Ref>"))]
    pub screens: Vec<String>,
    /// Per `screens`, the touch controller a finger on that glass presses, as `orbe press <ref>
    /// <x> <y>` names it, else null. A screen's controller is the one touch controller in the
    /// nearest part that holds the screen and any touch controller, or in the scene when no
    /// part does. A point is a pixel of the glass, from 0 at the left and top. Absent when no
    /// screen has one.
    #[serde(skip_serializing_if = "no_touch")]
    #[cfg_attr(test, schemars(with = "Vec<Option<crate::Ref>>"))]
    pub touch: Vec<Option<String>>,
}

fn no_touch(touch: &[Option<String>]) -> bool {
    touch.iter().all(Option::is_none)
}

/// The touch controller part a finger on the screen at `screen` presses: the one touch
/// controller in the nearest part above or at `screen` that holds any, or in the whole scene.
/// `None` when that level holds none or more than one.
pub(super) fn screen_touch<'a>(screen: &str, touch: &'a [String]) -> Option<&'a String> {
    let mut level = Some(screen);
    loop {
        let mut found = touch.iter().filter(|path| match level {
            Some(level) => path
                .strip_prefix(level)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.')),
            None => true,
        });
        match (found.next(), found.next()) {
            (Some(one), None) => return Some(one),
            (Some(_), Some(_)) => return None,
            (None, _) => level = level?.rsplit_once('.').map(|(up, _)| up),
        }
    }
}

/// A live param's ref, its engine part, the param, and the refs of the parts inside that the same
/// value goes to.
type LiveTarget = (String, String, orbe_scene::MapParam, Vec<String>);

/// The channels with what reads each: a logic signal, a probe column, a switch's engine name,
/// an LED chain's engine name.
#[derive(Default)]
pub(super) struct Bound {
    names: Channels,
    pins: Vec<usize>,
    leds: Vec<usize>,
    switches: Vec<String>,
    pixels: Vec<String>,
    horns: Vec<String>,
    screens: Vec<Screen>,
    /// Each live param, as `@pot1.position`.
    params: Vec<LiveTarget>,
}

/// Each screen channel's last glass: its source and its pixels. A sample reads the session
/// only, so this is the one thing it writes, and it changes nothing a reader sees.
pub(super) type Drawn = RefCell<Vec<Option<(Source, Arc<[u8]>)>>>;

/// A screen channel: its engine part, and the logic signal on the net of the pin that lights
/// its glass from behind, when it has one and a chip pin reads that net.
pub(super) struct Screen {
    engine: String,
    backlight: Option<usize>,
}

/// A world quantity's name: `temperature`, `humidity`, `light` or `pressure`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub(crate) enum WorldName {
    Temperature,
    Humidity,
    Light,
    Pressure,
}

impl From<Quantity> for WorldName {
    fn from(quantity: Quantity) -> Self {
        match quantity {
            Quantity::Temperature => Self::Temperature,
            Quantity::Humidity => Self::Humidity,
            Quantity::Light => Self::Light,
            Quantity::Pressure => Self::Pressure,
        }
    }
}

/// How a page's thumb walks a quantity's range.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Scale {
    /// Even steps of `step` from `min` to `max`.
    Linear { step: f64 },
    /// Round values: 0, then 1, 2, 3 and 5 times each power of ten, up to `max`.
    Log,
}

/// A world quantity the scene declares, as a page shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct WorldQuantity {
    pub(crate) name: WorldName,
    /// The unit of `min`, `max`, `start` and a frame's values, as the CLI writes it, such as `lx`.
    pub(crate) unit: &'static str,
    pub(crate) min: f64,
    pub(crate) max: f64,
    /// The value the scene gives it at t = 0.
    pub(crate) start: f64,
    pub(crate) scale: Scale,
}

impl WorldQuantity {
    fn new(quantity: Quantity, start: f64) -> Self {
        let row = quantity.row();
        let scale = match quantity {
            Quantity::Temperature => Scale::Linear { step: 0.5 },
            Quantity::Humidity => Scale::Linear { step: 1.0 },
            Quantity::Light => Scale::Log,
            Quantity::Pressure => Scale::Linear { step: 100.0 },
        };
        WorldQuantity {
            name: quantity.into(),
            unit: row.unit,
            min: row.min,
            max: row.max,
            start,
            scale,
        }
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A part's live param, as a page shows it: a slider or toggle, and the joint the param poses.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct LiveParam {
    /// The param, such as `@pot1.position`, as `orbe set` names it.
    #[cfg_attr(test, schemars(with = "crate::Ref"))]
    pub(crate) r#ref: String,
    /// The refs of the parts inside that the same value goes to, such as `@enc.encoder.detents`
    /// for `@enc.detents`.
    #[serde(skip)]
    pub(crate) inner: Vec<String>,
    /// The unit of the bounds, `step`, `start` and a frame's values, as the part file writes it,
    /// such as `1` or `m`. Empty for a bool param.
    pub(crate) unit: String,
    /// True for a boolean param (`0` or `1` in frames; `set` takes `true` or `false`). Absent
    /// when false.
    #[serde(default, rename = "bool", skip_serializing_if = "is_false")]
    pub(crate) is_bool: bool,
    /// The value stays at or above this, the param's `min`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) min: Option<f64>,
    /// The value stays at or below this, the param's `max`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) max: Option<f64>,
    /// The value stays above this, the param's `min_exclusive`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) above: Option<f64>,
    /// The value stays below this, the param's `max_exclusive`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) below: Option<f64>,
    /// The param's `step`: from one count to the next with unit `1`, else how far a slider moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) step: Option<f64>,
    /// The value the scene gives it at t = 0 (`0` or `1` for a bool param).
    pub(crate) start: f64,
}

/// A frame's `state`: the session's, or `stepping` for a frame read while a `step` runs, which
/// no reply says. A frame needs an open scene, so it is never `closed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum FrameState {
    Paused,
    Playing,
    Stopped,
    Faulted,
    Stepping,
}

/// The newest warning nothing accepted, and how many there are.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct OpenWarning {
    /// How many warnings nothing accepted the session has, this one too.
    pub count: usize,
    /// What it says, with no code, such as `led1.i averages 54 mA ...`.
    pub message: String,
    /// The part or pin it names first, such as `@led1.i`. Absent when it names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, schemars(with = "Option<crate::Ref>"))]
    pub r#ref: Option<String>,
}

impl OpenWarning {
    /// The one of `found` with the latest time. A warning the scene or a part accepted is left
    /// out, and so are a reading over now that is not a warning yet and the fault.
    fn newest(found: &[Diagnostic]) -> Option<OpenWarning> {
        let open = found
            .iter()
            .filter(|d| d.accepted().is_none() && !d.notice() && d.json["severity"] != "error");
        // A warning from the scene alone has no time, so any the run found is newer.
        let at = |d: &Diagnostic| d.json["t_ms"].as_f64().unwrap_or(-1.0);
        let count = open.clone().count();
        let newest = open.max_by(|a, b| at(a).total_cmp(&at(b)))?;
        Some(OpenWarning {
            count,
            message: newest.message().to_string(),
            r#ref: newest.json["refs"][0]
                .as_str()
                .filter(|name| !name.is_empty())
                .map(|name| format!("@{name}")),
        })
    }
}

/// The circuit at one time, as a frame shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub t_ps: u64,
    pub state: FrameState,
    /// A `play` tick is broken off here and goes on in the next call.
    pub mid_tick: bool,
    pub pins: Vec<u8>,
    /// Each LED's current in amperes, and its integral from t = 0 in ampere picoseconds.
    pub leds: Vec<(f64, f64)>,
    pub switches: Vec<u8>,
    /// Each addressable LED part's first LED, the red, green and blue it last latched.
    pub pixels: Vec<[u8; 3]>,
    /// Each servo's shaft angle in degrees, per `channels.horns`.
    pub horns: Vec<f64>,
    /// What each screen's glass shows.
    pub screens: Vec<Glass>,
    /// Each declared world quantity's value from `t_ps` on, or from where its last `set` lands
    /// when that is later, in table order. Empty when the scene declares none.
    pub world: Vec<f64>,
    /// Each live param's value, as `world` holds a quantity's, in the scene message's order.
    pub params: Vec<f64>,
    /// What each link carries, while a viewer shows it.
    pub currents: Option<Currents>,
    pub diagnostics: usize,
    pub warning: Option<OpenWarning>,
    /// The fault's diagnostic as `orbe get` prints it, with the hint a command refused for
    /// it prints, once the session faulted.
    pub fault: Option<String>,
}

/// What each link of the scene carries, through the engine's last step.
#[derive(Clone, Debug, PartialEq)]
pub struct Currents {
    /// Where the integrals begin. Two of one beginning share it.
    pub from_ps: u64,
    pub at_ps: u64,
    /// `None` for a link whose current is not known: one of several ways round a loop, or one on
    /// a bus whose bytes the session passes on whole.
    pub links: Vec<Option<Followed>>,
}

/// A screen's glass: `width` by `height` pixels of red, green, blue and alpha, a byte each, rows
/// top to bottom and each row left to right, and how much of its full light it gives.
///
/// Two glasses are equal when they share their pixels, give the same light and are both wrong or
/// both not. [`Open::glass`] shares the pixels for as long as none changes, so a comparison never
/// reads them.
#[derive(Clone, Debug)]
pub struct Glass {
    pub kind: &'static str,
    pub width: u16,
    pub height: u16,
    /// Shared with the samples before it while no pixel changes.
    pub rgba: Arc<[u8]>,
    /// From 0, dark, to 1, full, as [`orbe_engine::display::light`] gives it.
    pub light: f64,
    /// It shows a picture that will likely look wrong on the real screen, because a setting its
    /// glass needs is missing or different.
    pub wrong: bool,
}

impl Glass {
    pub(crate) fn same_pixels(&self, other: &Glass) -> bool {
        Arc::ptr_eq(&self.rgba, &other.rgba)
    }
}

impl PartialEq for Glass {
    fn eq(&self, other: &Glass) -> bool {
        self.same_pixels(other) && self.light == other.light && self.wrong == other.wrong
    }
}

/// What a glass is drawn from: the panel's state and its frame memory.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Source {
    panel: Panel,
    frame: FrameMemory,
}

/// A frame memory, by the generation its panel model counts, or by its bytes for a kind that
/// counts none. Each such kind's frame memory is a few hundred bytes, and an `st77916`'s, which
/// is 259,200, has a generation.
#[derive(Clone, Debug, PartialEq)]
enum FrameMemory {
    Generation(u64),
    Bytes(Vec<u8>),
}

/// `play`'s pace for a frame: simulated time over wall time as the session achieved it.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    pub ratio: f64,
}

impl Live {
    /// The text of each serial port of the scene, decoded as UTF-8, the same tails `serial
    /// contains` searches. Empty when no scene is open.
    pub fn serial(&self) -> Vec<crate::viewer::PortText<'_>> {
        self.open
            .as_ref()
            .map(|open| open.serial.view())
            .unwrap_or_default()
    }

    /// Every network line since `open`, as `step` lists them and `network contains` searches
    /// them. Empty when no scene is open.
    pub fn network(&self) -> super::NetworkLines<'_> {
        self.open
            .as_ref()
            .map(Open::network_lines)
            .unwrap_or_default()
    }

    /// Whether a scene is open.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The panels of the screen `r` names, left to right, or of the scene's only screen: what
    /// [`Self::glass`] reads. A chain of LED matrices in one part is one screen of several panels.
    pub fn panels(&self, r: Option<&Ref>) -> Result<Vec<usize>, Error> {
        let none = || Error::new(Code::NoSession, "no session is open", "run `open` first");
        let open = self.open.as_ref().ok_or_else(none)?;
        let engines = match r {
            Some(r) => open.screen_target(r)?.1,
            None => {
                let mut screens: Vec<(&String, Vec<String>)> = (open.refs.top.iter())
                    .map(|top| (top, open.ordered_screen_engines(top)))
                    .filter(|(_, engines)| !engines.is_empty())
                    .collect();
                if screens.len() > 1 {
                    let names: Vec<String> =
                        (screens.iter().map(|(top, _)| format!("`--screen @{top}`"))).collect();
                    return Err(Error::new(
                        Code::Usage,
                        format!("the scene has {} screens", names.len()),
                        format!("name one with {}", names.join(" or ")),
                    ));
                }
                let none = || Error::new(Code::NoReading, "the scene has no screen to film", "");
                screens.pop().ok_or_else(none)?.1
            }
        };
        let panel = |engine: &String| {
            (open.channels.screens.iter())
                .position(|screen| screen.engine == *engine)
                .expect("each screen has a channel")
        };
        Ok(engines.iter().map(panel).collect())
    }

    /// What each of `panels` shows now.
    pub fn glass(&self, panels: &[usize]) -> Vec<Glass> {
        (self.open.as_ref()).map_or(Vec::new(), |open| open.glasses(panels))
    }

    /// The URL of each part model the open scene's `scene` message names, read without building
    /// that message, whose wire search takes a while.
    pub fn model_urls(&self) -> impl Iterator<Item = &str> {
        self.open
            .iter()
            .flat_map(|open| open.view.parts.values())
            .filter_map(|part| part.model.as_deref())
    }

    /// The `scene` message for the open scene, built when a viewer first asks.
    pub fn scene(&self) -> Option<Value> {
        let open = self.open.as_ref()?;
        let message = open.message.get_or_init(|| self.scene_message(open));
        Some(message.clone())
    }

    fn scene_message(&self, open: &Open) -> Value {
        #[cfg(debug_assertions)]
        SCENES.with(|built| built.set(built.get() + 1));
        let world: Vec<WorldQuantity> = open
            .engine
            .world()
            .declared()
            .map(|(quantity, schedule)| WorldQuantity::new(quantity, schedule.initial().si.get()))
            .collect();
        let params: Vec<LiveParam> = open
            .channels
            .params
            .iter()
            .map(|(r, engine, spec, inner)| {
                let field = spec.field.as_deref().expect("a live param names its field");
                LiveParam {
                    r#ref: r.clone(),
                    inner: inner.clone(),
                    unit: spec.unit.clone(),
                    is_bool: spec.is_bool,
                    min: spec.min,
                    max: spec.max,
                    above: spec.above,
                    below: spec.below,
                    step: spec.step,
                    start: open
                        .engine
                        .part_level(&super::engine_name(engine), field)
                        .expect("a live param's part has a level")
                        .schedule
                        .initial()
                        .si
                        .get(),
                }
            })
            .collect();
        viewer::scene_message(
            &self.name,
            self.files.folder(Path::new(&open.scene)).as_deref(),
            self.reopen.as_deref(),
            &open.channels.names,
            &world,
            &params,
            &open.view,
        )
    }

    pub fn sample(&self) -> Option<Sample> {
        self.open.as_ref().and_then(Open::sample)
    }

    /// [`Sample::switches`] alone.
    pub(crate) fn switches(&self) -> Option<Vec<u8>> {
        self.open.as_ref().map(Open::switches)
    }

    /// Follows the current of each link of the open scene from now on, or stops. Following again
    /// goes on from where it began. A session that has ended follows nothing. It changes no
    /// result, and the next `open` stops it.
    pub(crate) fn show_currents(&mut self, on: bool) {
        if let Some(open) = &mut self.open {
            open.follow_links(on);
        }
    }

    /// Each link [`Self::show_currents`] follows, with where it runs.
    pub(crate) fn courses(&self) -> Vec<(&Link, Course)> {
        let Some((open, links)) = (self.open.as_ref()).and_then(|o| Some((o, o.links.as_ref()?)))
        else {
            return Vec::new();
        };
        let courses = crate::built::courses(&open.view, &open.channels.names, links);
        links.iter().zip(courses).collect()
    }

    /// Each part model's bytes the open scene draws, by the URL its part data's `model` gives,
    /// as the `scene` message's build read them. Empty when no scene is open.
    pub fn models(&self) -> BTreeMap<String, Arc<[u8]>> {
        self.open
            .as_ref()
            .map(|open| crate::viewer::models_of(&open.view))
            .unwrap_or_default()
    }

    /// The scene pins each wire end of the open scene reaches, by the end's name with no `@`,
    /// as the build sheet lists them, from the build `open` read. Empty when no scene is open.
    pub fn wire_pins(&self) -> BTreeMap<String, Vec<String>> {
        self.open
            .as_ref()
            .map(|open| open.wire_pins.clone())
            .unwrap_or_default()
    }
}

impl Progress<'_> {
    /// The text of each serial port, as [`Live::serial`] reads it.
    pub fn serial(&self) -> Vec<crate::viewer::PortText<'_>> {
        self.open.serial.view()
    }

    /// Every network line since `open`, as [`Live::network`] reads them.
    pub fn network(&self) -> super::NetworkLines<'_> {
        self.open.network_lines()
    }

    /// What each of `panels`, from [`Live::panels`], shows at this slice's end.
    pub fn glass(&self, panels: &[usize]) -> Vec<Glass> {
        self.open.glasses(panels)
    }

    /// A sample taken inside a step. It reads `stepping` unless the slice it follows stopped or
    /// faulted the session, which it reports as is. `None` where [`Live::sample`] has none.
    pub fn sample(&self) -> Option<Sample> {
        let sample = self.open.sample()?;
        Some(match sample.state {
            FrameState::Stopped | FrameState::Faulted => sample,
            _ => Sample {
                state: FrameState::Stepping,
                ..sample
            },
        })
    }
}

/// Each pressed switch's initial contact and its scheduled events, by engine name, from the
/// netlist, plus each key of any `ir_remote` part keyed as `<engine>::<key>`.
pub(super) fn contacts(json: &str) -> BTreeMap<String, (bool, Vec<(u64, bool)>)> {
    let netlist: Value = serde_json::from_str(json).expect("the reader writes JSON");
    let closed = |state: &Value| state.as_str() == Some("closed");
    let mut out: BTreeMap<String, (bool, Vec<(u64, bool)>)> = netlist["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part["kind"] == "switch" && part.get("closed").is_none())
        .filter_map(|part| {
            let events = part["events"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| Some((e["t_ps"].as_u64()?, closed(&e["state"]))))
                .collect();
            Some((
                part["name"].as_str()?.to_string(),
                (closed(&part["initial"]), events),
            ))
        })
        .collect();
    for part in netlist["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part["kind"] == "ir_remote")
    {
        let Some(name) = part["name"].as_str() else {
            continue;
        };
        let Some(keymap) = part["keymap"].as_object() else {
            continue;
        };
        for (key, def) in keymap {
            let Some(code) = def["code"].as_u64() else {
                continue;
            };
            let events = part["keys"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| e["code"].as_u64() == Some(code))
                .filter_map(|e| Some((e["t_ps"].as_u64()?, e["down"].as_bool()?)))
                .collect();
            out.insert(format!("{name}::{key}"), (false, events));
        }
    }
    out
}

impl Open {
    /// The scene's board pins that `snapshot` shows and that a chip pin drives, every LED the
    /// part data says glows, every pressable switch, and every addressable LED, each with what
    /// reads it.
    pub(super) fn bind_channels(&self) -> Result<Bound, Error> {
        let mut bound = Bound::default();
        let wired = self.wired_nets();
        for top in &self.refs.top {
            let part = &self.refs.parts[top];
            if !part.engine.is_empty() || self.holed(top) {
                continue;
            }
            for (pin, net) in &part.pins {
                let signal = net
                    .as_deref()
                    .filter(|net| wired.contains(*net))
                    .and_then(|net| self.signals.get(net));
                if let Some(&signal) = signal {
                    bound.names.pins.push(format!("@{top}.{pin}"));
                    bound.pins.push(signal);
                }
            }
        }
        let probe = read_probe(&self.engine, &self.refs)?;
        for (path, part) in &self.refs.parts {
            let Some(data) = self.view.parts.get(&part.ty) else {
                continue;
            };
            let column = data
                .readings
                .brightness
                .as_ref()
                .and_then(|_| part.readings.get("brightness"))
                .and_then(|reading| QUANTITIES.into_iter().find(|q| q.as_str() == reading.of))
                .and_then(|q| {
                    let engine = one_engine(path, part, Code::NoReading).ok()?;
                    let column = self.column(path, &engine, q).ok()?;
                    probe.refs().iter().position(|r| *r == column)
                });
            if let Some(column) = column {
                bound.names.leds.push(format!("@{path}"));
                bound.leds.push(column);
            }
            let switch = data
                .controls
                .press
                .as_ref()
                .and_then(|_| {
                    one_engine(path, part, Code::NotSettable)
                        .ok()
                        .or_else(|| self.remote_key(path).map(|(_, key, _)| key))
                })
                .filter(|engine| self.contacts.contains_key(engine));
            if let Some(engine) = switch {
                bound.names.switches.push(format!("@{path}"));
                bound.switches.push(engine);
            }
            let chain =
                rgb_reading(part).and_then(|_| one_engine(path, part, Code::NoReading).ok());
            if let Some(engine) = chain {
                bound.names.pixels.push(format!("@{path}"));
                bound.pixels.push(engine);
            }
            let horn =
                angle_reading(part).and_then(|_| one_engine(path, part, Code::NoReading).ok());
            if let Some(engine) = horn {
                bound.names.horns.push(format!("@{path}"));
                bound.horns.push(engine);
            }
            let screen =
                screen_reading(part).and_then(|_| one_engine(path, part, Code::NoReading).ok());
            if let Some(engine) = screen {
                let display = self
                    .engine
                    .display(&super::engine_name(&engine))
                    .expect("a part with a reading of screen is a display");
                let backlight =
                    orbe_engine::display::backlight_pin(display.panel().kind).and_then(|pin| {
                        let own = part.engine.iter().find(|e| e.name == engine)?;
                        self.signals.get(own.pins.get(pin)?).copied()
                    });
                bound.names.screens.push(format!("@{path}"));
                bound.screens.push(Screen { engine, backlight });
            }
        }
        let touch: Vec<String> = self
            .refs
            .parts
            .iter()
            .filter(|(_, part)| touch_engine(part).is_some())
            .map(|(path, _)| path.clone())
            .collect();
        bound.names.touch = bound
            .names
            .screens
            .iter()
            .map(|screen| screen_touch(&screen[1..], &touch).map(|path| format!("@{path}")))
            .collect();
        let mut live_by_target: BTreeMap<(String, String), LiveTarget> = BTreeMap::new();
        for (path, part) in &self.refs.parts {
            let depth = path.matches('.').count();
            for (param, spec) in &part.params {
                if !spec.live {
                    continue;
                }
                // A page draws a toggle, a slider over both bounds, or a stepper for a stepped
                // count with no bounds, such as an encoder's detents.
                let bounded = spec.is_bool
                    || ((spec.min.is_some() || spec.above.is_some())
                        && (spec.max.is_some() || spec.below.is_some()));
                let stepped = spec.step.is_some()
                    && spec.min.is_none()
                    && spec.above.is_none()
                    && spec.max.is_none()
                    && spec.below.is_none();
                if !bounded && !stepped {
                    continue;
                }
                let Some(field) = spec.field.as_deref() else {
                    continue;
                };
                let engine = match &spec.engine {
                    Some(engine) => engine.clone(),
                    None => match one_engine(path, part, Code::NotSettable) {
                        Ok(engine) => engine,
                        Err(_) => continue,
                    },
                };
                let engine_name = super::engine_name(&engine);
                if self.engine.part_level(&engine_name, field).is_none() {
                    continue;
                }
                let key = (engine.clone(), field.to_string());
                let r = format!("@{path}.{param}");
                match live_by_target.get_mut(&key) {
                    None => {
                        live_by_target.insert(key, (r, engine, spec.clone(), Vec::new()));
                    }
                    Some((shown, shown_engine, shown_spec, inner)) => {
                        let shown_depth = shown
                            .trim_start_matches('@')
                            .rsplit_once('.')
                            .map_or(0, |(p, _)| p.matches('.').count());
                        if depth < shown_depth {
                            inner.push(std::mem::replace(shown, r));
                            *shown_engine = engine;
                            *shown_spec = spec.clone();
                        } else {
                            inner.push(r);
                        }
                    }
                }
            }
        }
        let mut params: Vec<LiveTarget> = live_by_target.into_values().collect();
        params.sort_by(|(a_ref, _, a_spec, _), (b_ref, _, b_spec, _)| {
            let (a_path, a_name) = a_ref.rsplit_once('.').unwrap_or((a_ref, ""));
            let (b_path, b_name) = b_ref.rsplit_once('.').unwrap_or((b_ref, ""));
            a_path
                .cmp(b_path)
                .then_with(|| {
                    a_spec
                        .input_index
                        .unwrap_or(usize::MAX)
                        .cmp(&b_spec.input_index.unwrap_or(usize::MAX))
                })
                .then_with(|| a_name.cmp(b_name))
        });
        bound.params = params;
        Ok(bound)
    }

    /// What screen `k` of the channels shows now. The pixels are drawn only when the panel's
    /// state or its frame memory moved since the last glass of that screen, and are shared with
    /// it otherwise, so a tick with no new frame copies and compares no pixels. They are shared
    /// too when drawn again and none changed, as for a sketch that writes the same text in every
    /// loop.
    fn glass(&self, k: usize, screen: &Screen) -> Glass {
        let display = self
            .engine
            .display(&super::engine_name(&screen.engine))
            .expect("a part with a reading of screen is a display");
        let panel = display.panel();
        let source = Source {
            frame: match display.generation() {
                Some(generation) => FrameMemory::Generation(generation),
                None => FrameMemory::Bytes(display.image()),
            },
            panel,
        };
        let pin_high = screen
            .backlight
            .map(|signal| self.level_before_now(signal) == Level::High);
        let light = orbe_engine::display::light(&source.panel, pin_high);
        let mut drawn = self.glass.borrow_mut();
        if drawn.len() <= k {
            drawn.resize(k + 1, None);
        }
        let rgba = match &drawn[k] {
            Some((before, rgba)) if *before == source => Arc::clone(rgba),
            last => {
                let pixels = display.pixels();
                match last {
                    Some((_, rgba)) if **rgba == *pixels => Arc::clone(rgba),
                    _ => pixels.into(),
                }
            }
        };
        let glass = Glass {
            kind: source.panel.kind,
            width: source.panel.width,
            height: source.panel.height,
            rgba: Arc::clone(&rgba),
            light,
            wrong: display.glass_wrong(),
        };
        drawn[k] = Some((source, rgba));
        glass
    }

    fn glasses(&self, panels: &[usize]) -> Vec<Glass> {
        let glass = |&k: &usize| self.glass(k, &self.channels.screens[k]);
        panels.iter().map(glass).collect()
    }

    pub(super) fn mid_tick(&self) -> bool {
        self.playing && self.broken_off.is_some()
    }

    /// 1 for closed, 0 for open, per `channels.switches`.
    fn switches(&self) -> Vec<u8> {
        (self.channels.switches.iter())
            .map(|engine| u8::from(self.closed(engine)))
            .collect()
    }

    /// A switch's contact at `now`: the state after every edge strictly before it.
    fn closed(&self, engine: &str) -> bool {
        let now = self.engine.now().as_ps();
        let (initial, edges) = &self.contacts[engine];
        edges
            .iter()
            .rev()
            .find(|(at, _)| *at < now)
            .map_or(*initial, |(_, closed)| *closed)
    }

    fn follow_links(&mut self, on: bool) {
        if !on {
            self.links = None;
            self.engine.unfollow();
        } else if self.links.is_none() {
            let links = links(&self.view, &self.refs, &self.own_grounds, |part| {
                self.engine.at_pins(part)
            });
            let sums: Vec<_> = (links.iter())
                .map(|link| link.sum.clone().unwrap_or_default())
                .collect();
            let followed = self.engine.follow(&sums);
            let ended = self.engine.next_at().is_none();
            debug_assert!(followed || ended, "a link names its own netlist");
            self.links = followed.then_some(links);
        }
    }

    fn currents(&self) -> Option<Currents> {
        let (links, following) = (self.links.as_ref()?, self.engine.followed()?);
        let passed = |net: &str| following.passed.iter().any(|name| name.as_str() == net);
        Some(Currents {
            from_ps: following.from.as_ps(),
            at_ps: following.at.as_ps(),
            links: (links.iter().zip(&following.sums))
                .map(|(link, &sum)| (link.sum.is_some() && !passed(&link.net)).then_some(sum))
                .collect(),
        })
    }

    /// What a frame shows now. `None` when the engine's columns cannot be read, where the
    /// command's reply carries the fault.
    fn sample(&self) -> Option<Sample> {
        let probe = read_probe(&self.engine, &self.refs).ok()?;
        let bound = &self.channels;
        let found = self.diagnostics(&probe);
        Some(Sample {
            t_ps: self.engine.now().as_ps(),
            state: match self.engine.status() {
                Status::Running if self.playing => FrameState::Playing,
                Status::Running => FrameState::Paused,
                Status::Stopped => FrameState::Stopped,
                Status::Faulted => FrameState::Faulted,
            },
            mid_tick: self.mid_tick(),
            pins: bound
                .pins
                .iter()
                .map(|&k| u8::from(self.level_before_now(k) == Level::High))
                .collect(),
            leds: bound
                .leds
                .iter()
                .map(|&k| (probe.values()[k].get(), probe.integrals()[k]))
                .collect(),
            switches: self.switches(),
            pixels: bound
                .pixels
                .iter()
                .map(|engine| {
                    self.colors(engine)
                        .leds
                        .first()
                        .copied()
                        .unwrap_or_default()
                })
                .collect(),
            horns: bound
                .horns
                .iter()
                .map(|engine| self.angle_of(engine))
                .collect(),
            screens: bound
                .screens
                .iter()
                .enumerate()
                .map(|(k, screen)| self.glass(k, screen))
                .collect(),
            world: self
                .engine
                .world()
                .declared()
                .map(|(quantity, schedule)| {
                    let now = self.engine.now();
                    let from = self
                        .world_sets
                        .get(&quantity)
                        .map_or(now, |&at| at.max(now));
                    schedule.after(from).si.get()
                })
                .collect(),
            params: bound
                .params
                .iter()
                .map(|(_, engine, spec, _)| {
                    let field = spec.field.as_deref().expect("a live param names its field");
                    let now = self.engine.now();
                    let from = self
                        .param_sets
                        .get(&(engine.clone(), field.to_string()))
                        .map_or(now, |&at| at.max(now));
                    self.engine
                        .part_level(&super::engine_name(engine), field)
                        .expect("a live param's part has a level")
                        .schedule
                        .after(from)
                        .si
                        .get()
                })
                .collect(),
            currents: self.currents(),
            diagnostics: found.len(),
            warning: OpenWarning::newest(&found),
            fault: self.engine.fault().map(|fault| {
                // The hint names the session's commands. A person reads it beside a terminal,
                // which takes them as `orbe`'s.
                let hint = self
                    .faulted()
                    .hint
                    .replace("`get`", "`orbe get`")
                    .replace("then `open`", "then run `orbe open`");
                format!("{}\n  hint: {hint}", self.diagnostic(fault).text().as_str())
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_takes_the_one_touch_controller_of_the_nearest_part_that_holds_one() {
        let touch = |paths: &[&str]| paths.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let two_modules = touch(&["left.tp", "right.tp"]);
        assert_eq!(
            screen_touch("left.lcd", &two_modules),
            Some(&two_modules[0])
        );
        assert_eq!(
            screen_touch("right.lcd", &two_modules),
            Some(&two_modules[1])
        );
        // A screen on its own takes the scene's one controller, and none when there are two.
        assert_eq!(
            screen_touch("lcd", &touch(&["tp"])),
            Some(&"tp".to_string())
        );
        assert_eq!(screen_touch("lcd", &two_modules), None);
        // Two controllers in the nearest part that holds any is no pairing, not a guess.
        assert_eq!(
            screen_touch("board.lcd", &touch(&["board.a", "board.b"])),
            None
        );
        // A deeper controller counts for the part that holds it.
        let deep = touch(&["board.panel.ctp.ic"]);
        assert_eq!(screen_touch("board.lcd", &deep), Some(&deep[0]));
        // `board` is no prefix of `boardx`.
        assert_eq!(
            screen_touch("board.lcd", &touch(&["boardx.tp", "other.tp"])),
            None
        );
        assert_eq!(screen_touch("lcd", &[]), None);
    }

    #[test]
    fn world_names_are_the_table() {
        let wire: Vec<String> = Quantity::ALL
            .into_iter()
            .map(|quantity| {
                serde_json::to_value(WorldName::from(quantity))
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        let names: Vec<&str> = Quantity::ALL
            .iter()
            .map(|quantity| quantity.name())
            .collect();
        assert_eq!(wire, names);
    }
}
