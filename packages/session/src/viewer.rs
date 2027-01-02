//! What a session says to the viewers that watch it, and how it reads what they send. The CLI's
//! WebSocket and a browser's Worker both speak through this, so a viewer gets the same messages
//! from either. `packages/viewer/src/protocol.ts` is generated from these types, and
//! `scripts/bless.sh` rewrites it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use orbe_scene::View;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Files;
use crate::built::{Built, Course};
use crate::command::{Command, ParamSet, Touch, spec};
use crate::currents::LinkKind;
use crate::live::{
    Channels, Currents, FrameState, Glass, Live, LiveParam, NetworkLines, OpenWarning, Pace,
    Sample, WorldQuantity,
};
use crate::reply::{Code, Data, Envelope, Error, Reply};
use crate::target::Ref;

/// `play` ticks this often, and each runs the wall time since the last, at speed 1. A tick runs
/// at most this much simulated time and [`CATCH_UP`], so a slow engine plays in slow motion and
/// a command waits at most about one tick. A `step` sends viewers a frame at most this often.
pub const TICK: Duration = Duration::from_millis(16);

/// The most simulated time past one [`TICK`] a `play` tick runs to make up wall time earlier
/// ticks did not run, such as when the machine wakes a tick late.
pub const CATCH_UP: Duration = Duration::from_millis(4);

/// The most wall time `play` carries into later ticks. Past it, a stall or a slow engine is lost
/// to slow motion, and play does not race to make it up.
pub const OWED: Duration = Duration::from_millis(64);

/// The most UTF-8 bytes of serial text one frame carries. A page holds the same bound.
const SERIAL_FRAME: usize = 4096;

/// The most network lines one frame carries, and the most a join shows. A page holds the same
/// bound.
const NETWORK_FRAME: u64 = 256;

/// The most UTF-8 bytes of one network line a frame carries. A longer line, such as an MQTT
/// publish with a large payload, is cut there and ends in `…`.
const NETWORK_LINE: usize = 1024;

/// The commands a viewer sends. `get` and `snapshot` only read, so a page shows a pin's voltage,
/// a part's current and the diagnostics as `orbe get` prints them.
pub(crate) const SENT: [&str; 7] = [
    "press", "release", "play", "pause", "set", "get", "snapshot",
];

/// What a page sends when a hand lets go of what it dragged. No command of the CLI does it, and
/// it changes nothing: it tells the log of a project where the drag ended.
pub const LET_GO: &str = "let_go";

/// What a page sends to see the current in each wire, as `{"cmd": "currents", "on": true}`, or
/// to stop. No command of the CLI does it, and it changes no result.
pub const CURRENTS: &str = "currents";

/// A message's `type`: a type with the one value `$name`.
macro_rules! tag {
    ($tag:ident, $name:literal) => {
        #[derive(Serialize)]
        #[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
        pub(crate) enum $tag {
            #[serde(rename = $name)]
            Tag,
        }
    };
}

tag!(SceneTag, "scene");
tag!(FrameTag, "frame");
tag!(ReplyTag, "reply");
tag!(TestedTag, "tested");
tag!(ClosedTag, "closed");

/// The scene a session opened, sent once per `open`, with the refs each frame array follows.
#[derive(Serialize)]
#[cfg_attr(
    test,
    derive(schemars::JsonSchema),
    schemars(extend("allOf" = [{ "$ref": "./view#/$defs/View" }]))
)]
pub(crate) struct SceneMessage<'a> {
    r#type: SceneTag,
    session: &'a str,
    /// The project's name, the folder that holds the scene file. Absent for a scene with no
    /// folder, such as a Block a page runs itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<&'a str>,
    /// The command that opens this scene again from its project's folder, such as `orbe open
    /// --headed`. Absent for a scene no `orbe` opened.
    #[serde(skip_serializing_if = "Option::is_none")]
    reopen: Option<&'a str>,
    channels: &'a Channels,
    /// Each world quantity the scene declares, in table order, which each frame's `world`
    /// follows. Absent when the scene declares none.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    world: &'a [WorldQuantity],
    /// Each live param of the scene's parts, such as a potentiometer's position, which each
    /// frame's `params` follows. A page shows a slider for each and poses any joint `by` it.
    /// Absent when the scene has none.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    params: &'a [LiveParam],
    /// The scene as the viewer draws it, built from the view below and the parts' models.
    built: Built,
    #[serde(flatten)]
    #[cfg_attr(test, schemars(skip))]
    view: &'a View,
}

/// The `scene` message of `view` in the session `session`.
pub(crate) fn scene_message(
    session: &str,
    project: Option<&str>,
    reopen: Option<&str>,
    channels: &Channels,
    world: &[WorldQuantity],
    params: &[LiveParam],
    view: &View,
) -> Value {
    let message = SceneMessage {
        r#type: SceneTag::Tag,
        session,
        project,
        reopen,
        channels,
        world,
        params,
        built: crate::built::build(view, channels, params),
        view,
    };
    serde_json::to_value(message).expect("a scene message serializes")
}

/// The circuit at `t_ps`, indexed by the scene's `channels`.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct FrameMessage<'a> {
    r#type: FrameTag,
    seq: u64,
    t_ps: u64,
    state: FrameState,
    /// 0 for low, 1 for high, per `channels.pins`.
    #[cfg_attr(test, schemars(extend("items" = { "enum": [0, 1] })))]
    pins: &'a [u8],
    /// Mean current in amperes since the previous frame, per `channels.leds`. The frame after a
    /// page joins carries the present current. A frame sent in the middle of a `play` tick repeats
    /// the one before, and the tick's own frame gives the mean over the whole tick.
    led_a: &'a [f64],
    /// 1 for closed, 0 for open, per `channels.switches`.
    #[cfg_attr(test, schemars(extend("items" = { "enum": [0, 1] })))]
    switches: &'a [u8],
    /// Red, green and blue from 0 to 255, per `channels.pixels`: the colour that part's first LED
    /// last latched, black before its first latch.
    pixel_rgb: &'a [[u8; 3]],
    /// The shaft angle in degrees, per `channels.horns`. Absent when the scene has no servo.
    #[serde(skip_serializing_if = "Option::is_none")]
    horn_deg: Option<&'a [f64]>,
    /// Per `channels.screens`, the glass of each screen that shows something new since the
    /// previous frame, else null. Absent when no screen changed. The first frame a page gets
    /// carries every screen.
    #[serde(skip_serializing_if = "Option::is_none")]
    screens: Option<Vec<Option<ScreenImage>>>,
    /// How much of its full light each screen's glass gives, per `channels.screens`, from 0,
    /// dark, to 1, full. A panel lit from behind gives its backlight's PWM duty, the share of
    /// each period its backlight pin is high, so a page dims the glass by it. Every other screen
    /// gives 1, because its glass already shows its light. Absent when the scene has no screen.
    #[serde(skip_serializing_if = "Option::is_none")]
    screen_light: Option<&'a [f64]>,
    /// Per `channels.screens`, whether that screen's picture will likely look wrong on the real
    /// part, because it came with a setting its glass needs missing or different, as
    /// `chip.glass_settings` tells once a start. It holds until the settings are right or the
    /// screen goes dark. Absent when no screen's will.
    #[serde(skip_serializing_if = "Option::is_none")]
    screen_wrong: Option<&'a [bool]>,
    /// Each value per the scene's `world`: the value from `t_ps` on, or from where the
    /// quantity's last `set` lands when that is later, so a `set` shows while paused. Absent
    /// when the scene declares none.
    #[serde(skip_serializing_if = "Option::is_none")]
    world: Option<&'a [f64]>,
    /// Each value per the scene's `params`: the value from `t_ps` on, or from where the param's
    /// last `set` lands when that is later. Absent when the scene has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<&'a [f64]>,
    /// On a frame from a `play` tick: simulated time over wall time in that tick, as the session
    /// achieved it. Under 1 when the engine runs slower than real time.
    #[serde(skip_serializing_if = "Option::is_none")]
    ratio: Option<f64>,
    /// What each link carries, while a viewer shows it. Absent until the circuit moves on from
    /// the frame before, and in the middle of a `play` tick.
    #[serde(skip_serializing_if = "Option::is_none")]
    currents: Option<CurrentsNow>,
    /// How many diagnostics the session has, warnings and the fault.
    diagnostics: usize,
    /// The newest warning nothing accepted. Absent while there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<&'a OpenWarning>,
    /// The diagnostic that faulted the session, as `orbe get` prints it, such as
    /// `error[solver.convergence] Newton did not converge ...`, then the `hint:` line a refused
    /// command prints. Absent unless `state` is `faulted`.
    #[serde(skip_serializing_if = "Option::is_none")]
    fault: Option<&'a str>,
    /// What each serial port sent since the previous frame, at most 4096 bytes a port, or the
    /// bounded logs a join shows. A port that sent nothing new is left out. Absent when none
    /// sent.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    serial: Vec<SerialText>,
    /// Network lines new since the previous frame, at most 256, or the bounded log a join
    /// shows. Absent when none arrived and this frame is not a join's view of lines the session
    /// already has.
    #[serde(skip_serializing_if = "Option::is_none")]
    network: Option<NetworkText>,
}

/// What each of [`CurrentLinks`]'s links carries, in amperes, positive from its first end to its
/// second. Null where that is not known, as `splits` says, or because the link is on a bus whose
/// bytes the session passes on whole.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct CurrentsNow {
    /// The simulated time the means cover, since the frame before. 0 on the first, which gives
    /// the present current.
    over_ps: u64,
    mean: Vec<Option<f64>>,
    /// The root of the mean square. It is the size of `mean` for a steady current, and above it
    /// for one that switches or turns round.
    rms: Vec<Option<f64>>,
}

impl CurrentsNow {
    /// `None` when no step landed since `last`. The integrals of an earlier following say nothing
    /// of this one, so past those it gives the present current.
    fn of(last: Option<&Currents>, now: &Currents) -> Option<CurrentsNow> {
        let last = last.filter(|last| last.from_ps == now.from_ps);
        let over_ps = last.map_or(0, |last| now.at_ps - last.at_ps);
        if last.is_some() && over_ps == 0 {
            return None;
        }
        let of_link = |(k, link): (usize, &Option<orbe_engine::Followed>)| {
            let link = link.as_ref()?;
            let Some(last) = last else {
                return Some((link.now, link.now.abs()));
            };
            let (before, span) = (last.links[k].as_ref()?, over_ps as f64);
            let square = (link.square - before.square) / span;
            Some((
                (link.integral - before.integral) / span,
                square.max(0.0).sqrt(),
            ))
        };
        // A page shows three digits.
        let short = |amperes: f64| match amperes.abs() < 1e-9 {
            true => 0.0,
            false => format!("{amperes:.3e}").parse().unwrap_or(amperes),
        };
        let (mean, rms) = (now.links.iter().enumerate())
            .map(|each| {
                of_link(each)
                    .map(|(mean, rms)| (short(mean), short(rms)))
                    .unzip()
            })
            .unzip();
        Some(CurrentsNow { over_ps, mean, rms })
    }
}

/// Each wire, strip and leg some part's current can take, and what it carries now.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct CurrentLinks {
    links: Vec<CurrentLink>,
    now: CurrentsNow,
}

/// One link of the scene that carries current.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct CurrentLink {
    kind: LinkKind,
    /// Pin refs. A leg and a pin end at the part itself, such as `@led1`.
    #[cfg_attr(test, schemars(with = "[crate::Ref; 2]"))]
    ends: [String; 2],
    /// It is one of several ways to one place, such as round a loop of its net, so how much of
    /// the current takes it is not known.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    splits: bool,
    /// The one of `built.wires` that draws it. Absent for what is no wire, and for a wire that
    /// is not drawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    wire: Option<usize>,
    /// Where a strip, a leg or a pin runs, from its first end to its second, in the viewer's
    /// world. A line inside a part joins its legs, and is not the path the current takes there.
    /// Absent for a wire, and for what is not drawn.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, schemars(schema_with = "crate::built::vec3s"))]
    points: Vec<[f64; 3]>,
}

impl CurrentLinks {
    fn of(live: &Live) -> Option<CurrentLinks> {
        let now = CurrentsNow::of(None, live.sample()?.currents.as_ref()?)?;
        let links = (live.courses().into_iter())
            .map(|(link, course)| {
                let (wire, points) = match course {
                    Course::Wire(k) => (Some(k), Vec::new()),
                    Course::Line(points) => (None, points),
                    Course::Hidden => (None, Vec::new()),
                };
                CurrentLink {
                    kind: link.kind,
                    ends: link.ends.clone(),
                    splits: link.sum.is_none(),
                    wire,
                    points,
                }
            })
            .collect();
        Some(CurrentLinks { links, now })
    }
}

/// What a screen's glass shows: `width` by `height` pixels, rows top to bottom and each row
/// left to right, red, green, blue and alpha a byte each, in base64, and whether any pixel
/// reads lit under the engine's display rule.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct ScreenImage {
    width: u16,
    height: u16,
    rgba: String,
    lit: bool,
}

impl ScreenImage {
    fn of(glass: &Glass) -> ScreenImage {
        ScreenImage {
            width: glass.width,
            height: glass.height,
            rgba: base64(&glass.rgba),
            lit: orbe_engine::display::has_lit(glass.kind, &glass.rgba),
        }
    }
}

/// `bytes` in base64 with padding, RFC 4648 section 4.
pub fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = chunk
            .iter()
            .enumerate()
            .fold(0u32, |word, (k, &b)| word | u32::from(b) << (16 - 8 * k));
        for k in 0..4 {
            text.push(if k <= chunk.len() {
                char::from(DIGITS[(word >> (18 - 6 * k) & 0x3f) as usize])
            } else {
                '='
            });
        }
    }
    text
}

/// The text of one serial port as the session keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortText<'a> {
    /// The scene's part, such as `left`.
    pub part: &'a str,
    /// The port on its chip, such as `USART0`.
    pub port: &'a str,
    pub text: &'a str,
    /// Absolute UTF-8 index of the first byte of `text`. Bytes before this were trimmed.
    pub start: u64,
}

/// Text one serial port sent since the previous frame, at most 4096 UTF-8 bytes. The session
/// keeps one tail for each port, decoded as UTF-8 the way `serial contains` searches it.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct SerialText {
    /// The scene's part that sent it, such as `left`.
    r#ref: String,
    /// The port on its chip, such as `USART0`.
    port: String,
    /// UTF-8 byte index in the port's text where `text` starts.
    from: u64,
    /// The bytes to append, or, when `replace` is true, the text to show instead. At most 4096
    /// bytes. A continuation longer than that is this many bytes now and the rest on later frames.
    text: String,
    /// True when `text` is not an append onto the bytes already sent at `from`. The session's
    /// text was shortened or replaced, including after `open`, or this is the bounded log a
    /// viewer that just joined should show.
    #[serde(skip_serializing_if = "Option::is_none")]
    replace: Option<bool>,
    /// True when `text` leaves out earlier bytes. The session trimmed them before this frame,
    /// including bytes a viewer never received. A page says "earlier output trimmed" at that
    /// cut. Absent when nothing before `text` was left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    trimmed: Option<bool>,
}

/// Network lines since the previous frame, at most 256: what the scene's network did, each as
/// the line `step` lists and `network contains` searches, such as `mqtt broker pub cmd/relay on`.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct NetworkText {
    /// Index of the first of `lines` in the session's network lines, which count from 0 at
    /// `open`.
    from: u64,
    /// The lines to append, or, when `replace` is true, the lines to show instead. At most 256.
    /// More new lines than that are these now and the rest on later frames.
    lines: Vec<NetworkLine>,
    /// True when `lines` is not an append onto the lines already sent before `from`. A new
    /// scene opened, or this is the bounded log a viewer that just joined should show.
    #[serde(skip_serializing_if = "Option::is_none")]
    replace: Option<bool>,
    /// True when `lines` leaves out earlier lines the session still has: a joined view of a log
    /// longer than 256 lines. Absent when nothing before `lines` was left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    trimmed: Option<bool>,
}

/// One thing the network did.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct NetworkLine {
    /// When the network did it, in picoseconds since t = 0.
    t_ps: u64,
    /// The line as `step` lists it, such as `dhcp board 192.168.4.2`. At most 1024 UTF-8 bytes:
    /// a longer line is cut there and ends in `…`.
    text: String,
}

/// The reply to the viewer's command `id`. Only the viewer that sent the command gets it. `id`
/// is null when the command was not JSON with a number `id`.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct ReplyMessage<'a> {
    r#type: ReplyTag,
    id: Option<u64>,
    reply: Envelope<'a>,
    /// On the reply to `currents` with `on`: every link and its present current, so a page can
    /// draw them before the next frame. Absent on a session that ended before anyone asked, whose
    /// currents are not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    currents: Option<CurrentLinks>,
}

/// What the last `orbe test` run says of the project the page shows. Sent after each `scene`, and
/// again when it changes: a test begins or ends, or a file it rests on is no longer the same.
/// Only the process `orbe open` starts sends one, so a Block a page runs itself has none.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct TestedMessage {
    r#type: TestedTag,
    pub state: TestedState,
    /// The state in a few words, such as `3 tests passed`, `1 of 3 tests failed` or `led1 not checked`.
    pub label: String,
    /// Why there is no result that holds, or why it is less than sure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// What brings a result that holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// When the run ended, in seconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_s: Option<u64>,
    /// Each test, the ones that did not pass first and the ones left out last.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<TestedTest>,
    /// Each part no `expect` read, by its path, such as `led1` or `ring (10 of its 16 outputs)`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub never_checked: Vec<String>,
    /// What else the verdict lists, such as its problems.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lists: Vec<TestedList>,
}

impl TestedMessage {
    /// A message of `state` with nothing listed.
    pub fn new(state: TestedState, label: impl Into<String>) -> TestedMessage {
        TestedMessage {
            r#type: TestedTag::Tag,
            state,
            label: label.into(),
            why: None,
            next: None,
            at_s: None,
            tests: Vec::new(),
            never_checked: Vec::new(),
            lists: Vec::new(),
        }
    }
}

/// How a page shows the word.
#[derive(Clone, Copy, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TestedState {
    /// Every test ran and passed on the files as they are now, and there is nothing to know.
    Tested,
    /// A test failed, or the build has a problem.
    Failed,
    /// Neither, for the reason the label gives.
    Unsure,
    /// The scene is outside a project, where `orbe test` keeps no result.
    NoProject,
}

/// How one test ended in the last run.
#[derive(Deserialize, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct TestedTest {
    /// Its path from the project's folder, such as `tests/button.test`.
    pub file: String,
    /// The comment it starts with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    pub outcome: TestedOutcome,
    /// Where and why it did not pass.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// How a test ended.
#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TestedOutcome {
    Passed,
    /// A line failed, or the test could not run.
    Failed,
    /// Every line passed, and the build has a problem nothing accepts or expects.
    Problem,
    /// It came to something orbe cannot run.
    Stopped,
    /// The last run left it out.
    NotRun,
}

/// Lines of the verdict of one kind.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct TestedList {
    pub title: &'static str,
    pub lines: Vec<String>,
}

/// The session ended, with why, such as ``It was closed with `orbe close`.`` Nothing follows.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct ClosedMessage<'a> {
    r#type: ClosedTag,
    reason: &'a str,
}

/// A viewer's command, `{"id": 1, "cmd": "press", "ref": "@btn1"}`, parsed by the CLI's own
/// table, as `orbe press @btn1` would be, with the `id` its reply carries back.
pub fn command(text: &str) -> (Option<u64>, Result<Command, Error>) {
    let usage = |message: String| {
        Error::new(
            Code::Usage,
            message,
            "a viewer sends press, release, play, pause, set, get or snapshot, as {\"id\": 1, \"cmd\": \"press\", \"ref\": \"@btn1\"}",
        )
    };
    let Ok(message) = serde_json::from_str::<Value>(text) else {
        return (None, Err(usage("a viewer's command is not JSON".into())));
    };
    let id = message["id"].as_u64();
    let name = message["cmd"].as_str().unwrap_or_default();
    let parsed = match spec(name) {
        Some(spec) if SENT.contains(&name) => spec
            .command(&viewer_args(name, &message), Path::new(""))
            .map_err(|reason| Error::new(Code::Usage, reason, "")),
        _ => Err(usage(format!("`{name}` is not a command a viewer sends"))),
    };
    (id, parsed)
}

/// The words after the command name. `set` takes `quantity` or a param's `ref`, and `value`. The
/// others take `ref`, and a `press` on a touch controller also takes the point's `x` and `y`.
fn viewer_args(name: &str, message: &Value) -> Vec<String> {
    if name == "set" {
        let quantity = message["ref"]
            .as_str()
            .or_else(|| message["quantity"].as_str())
            .unwrap_or("")
            .to_string();
        let value = match message.get("value") {
            Some(Value::Number(number)) => number.to_string(),
            Some(Value::Bool(flag)) => flag.to_string(),
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        };
        return vec![quantity, value];
    }
    let mut words: Vec<String> = message["ref"]
        .as_str()
        .map(String::from)
        .into_iter()
        .collect();
    if name == "press" && (message.get("x").is_some() || message.get("y").is_some()) {
        for axis in ["x", "y"] {
            words.push(match &message[axis] {
                Value::Number(number) => number.to_string(),
                Value::String(text) => text.clone(),
                _ => String::new(),
            });
        }
    }
    words
}

/// Runs a viewer's command text on `live`: the reply, and the message that carries it back to
/// that viewer alone.
pub fn answer(live: &mut Live, text: &str) -> (Reply, Value) {
    if let Some(on) = wants_currents(text) {
        return answer_currents(live, text, on, on);
    }
    answer_to(live, text, |_, _| {})
}

/// The `on` of a [`CURRENTS`] message.
fn wants_currents(text: &str) -> Option<bool> {
    let message = serde_json::from_str::<Value>(text).ok()?;
    (message["cmd"] == CURRENTS).then(|| message["on"] == true)
}

/// The answer to a viewer that shows the currents, or stops with `on` false. `any` says whether
/// some viewer still shows them.
fn answer_currents(live: &mut Live, text: &str, on: bool, any: bool) -> (Reply, Value) {
    live.show_currents(any);
    let reply = live.report(Data::None);
    let currents = on.then(|| CurrentLinks::of(live)).flatten();
    let message = reply_message(command(text).0, &reply, currents);
    (reply, message)
}

fn reply_message(id: Option<u64>, reply: &Reply, currents: Option<CurrentLinks>) -> Value {
    let message = ReplyMessage {
        r#type: ReplyTag::Tag,
        id,
        reply: reply.envelope(&crate::reply::Show::default()),
        currents,
    };
    serde_json::to_value(message).expect("a reply message serializes")
}

fn lets_go(text: &str) -> bool {
    serde_json::from_str::<Value>(text).is_ok_and(|message| message["cmd"] == LET_GO)
}

/// [`answer`], with `ran` told of the command and its reply.
fn answer_to(live: &mut Live, text: &str, ran: impl FnOnce(&Command, &Reply)) -> (Reply, Value) {
    let (id, command) = command(text);
    let reply = match command {
        Ok(command) => {
            let reply = live.run_from_viewer(&command);
            ran(&command, &reply);
            reply
        }
        Err(_) if lets_go(text) => live.report(Data::None),
        Err(error) => live.refuse(error),
    };
    let message = reply_message(id, &reply, None);
    (reply, message)
}

/// Who runs a session's commands: the CLI, or one of its viewers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Who {
    Cli,
    Viewer(u64),
}

/// What each viewer's hand holds, so the session lets go of it when that viewer leaves, however it
/// went. What the CLI or another viewer holds too stays held.
#[derive(Default)]
pub struct Hands {
    /// Who pressed each switch or touch controller that is still pressed, by its path.
    pressed: BTreeMap<String, BTreeSet<Who>>,
    /// The viewer that last moved a param away from where it springs back to, and that value, by
    /// the param's path.
    sprung: BTreeMap<String, (u64, f64)>,
    /// The viewers that show the current in each wire.
    currents: BTreeSet<u64>,
}

impl Hands {
    /// [`answer`] for the viewer `id`.
    pub fn answer(&mut self, live: &mut Live, id: u64, text: &str) -> (Reply, Value) {
        if let Some(on) = wants_currents(text) {
            match on {
                true => self.currents.insert(id),
                false => self.currents.remove(&id),
            };
            return answer_currents(live, text, on, !self.currents.is_empty());
        }
        let rest = serde_json::from_str::<Value>(text).map_or(None, |m| m["rest"].as_f64());
        answer_to(live, text, |command, reply| {
            self.note(Who::Viewer(id), command, reply);
            if let (Command::SetParam(set), Some(rest), true) = (command, rest, reply.ok()) {
                self.sprung.insert(set.target.path(), (id, rest));
            }
        })
    }

    /// Notes a command the CLI ran.
    pub fn ran(&mut self, command: &Command, reply: &Reply) {
        self.note(Who::Cli, command, reply);
    }

    fn note(&mut self, who: Who, command: &Command, reply: &Reply) {
        match command {
            Command::Open(_) if reply.ok() => *self = Hands::default(),
            Command::Release(target) if reply.ok() => {
                self.pressed.remove(&target.path());
            }
            Command::SetParam(set) if reply.ok() => {
                self.sprung.remove(&set.target.path());
            }
            Command::Press(target) | Command::Touch(Touch { target, .. }) => {
                let by = self.pressed.entry(target.path()).or_default();
                // A press of what someone already holds is refused, and holds it too.
                let already = |error: &Error| error.code == Code::NoChange && !by.is_empty();
                if reply.error.as_ref().is_none_or(already) {
                    by.insert(who);
                }
            }
            _ => {}
        }
    }

    /// Lets go of what only the viewer `id` held, and gives the reply of each command that did.
    pub fn left(&mut self, live: &mut Live, id: u64) -> Vec<Reply> {
        if self.currents.remove(&id) && self.currents.is_empty() {
            live.show_currents(false);
        }
        let mut commands = Vec::new();
        self.pressed.retain(|path, by| {
            if by.remove(&Who::Viewer(id)) && by.is_empty() {
                commands.extend(at(path).map(Command::Release));
            }
            !by.is_empty()
        });
        self.sprung.retain(|path, &mut (by, rest)| {
            if by == id {
                let text = rest.to_string();
                commands
                    .extend(at(path).map(|target| Command::SetParam(ParamSet { target, text })));
            }
            by != id
        });
        (commands.iter().map(|command| live.run_from_viewer(command))).collect()
    }
}

/// The ref of `path`.
fn at(path: &str) -> Option<Ref> {
    Ref::parse(&format!("@{path}")).ok()
}

/// The last message a viewer gets, with why the session ended.
pub fn closed(reason: &str) -> Value {
    let message = ClosedMessage {
        r#type: ClosedTag::Tag,
        reason,
    };
    serde_json::to_value(message).expect("a closed message serializes")
}

/// The `scene` message of the catalog part `id` drawn on its own, as a part's page shows it,
/// with no session behind it: the part is the one instance, named `id` with each `-` written
/// `_`, and no channel follows it. Each param the part requires and gives no default takes its
/// `example`, so a resistor draws its bands. `parts` holds each catalog part's files by
/// `<id>/<path>`, the part's and every part it is built from. A part that is missing or does
/// not parse is the error, as text.
pub fn part_scene(id: &str, parts: Vec<(String, Vec<u8>)>) -> Result<Value, String> {
    part_layout(id, parts).map(|(scene, _)| scene)
}

/// [`part_scene`], with each model's bytes by the URL the message gives it, for a drawing that
/// reads the models itself.
pub fn part_layout(id: &str, parts: Vec<(String, Vec<u8>)>) -> Result<Layout, String> {
    let block = json!({ "format": 1, "block": id, "version": "0.0.0", "title": id, "board": id, "license": "MIT" });
    let mut entry = serde_json::Map::new();
    entry.insert("type".into(), id.into());
    let file = format!("{id}/part.jsonc");
    let written = parts
        .iter()
        .find(|(path, _)| *path == file)
        .and_then(|(_, bytes)| std::str::from_utf8(bytes).ok())
        .and_then(|text| orbe_scene::read_value(text).ok());
    if let Some(part) = written {
        for (name, param) in part["params"].as_object().into_iter().flatten() {
            let example = param.get("example").filter(|_| {
                param["required"].as_bool() == Some(true) && param.get("default").is_none()
            });
            if let Some(example) = example {
                entry.insert(name.clone(), example.clone());
            }
        }
    }
    let scene = json!({ "format": 1, "parts": { id.replace('-', "_"): entry } });
    let files = Files::memory([
        (orbe_scene::BLOCK, block.to_string().into_bytes()),
        ("scene.jsonc", scene.to_string().into_bytes()),
    ])
    .with_catalog(parts);
    let view = orbe_scene::view(&files, Path::new("scene.jsonc"))
        .map_err(|found| orbe_scene::Diagnostic::list(&found))?;
    Ok((
        scene_message(id, None, None, &Channels::default(), &[], &[], &view),
        models_of(&view),
    ))
}

/// A `scene` message, with each model's bytes by its URL.
pub type Layout = (Value, BTreeMap<String, Arc<[u8]>>);

/// The `scene` message of the scene file at `path`, built at rest with no session behind it,
/// as a build sheet draws it.
pub fn layout_scene(files: &Files, path: &Path) -> Result<Layout, String> {
    let view =
        orbe_scene::view(files, path).map_err(|found| orbe_scene::Diagnostic::list(&found))?;
    Ok((
        scene_message("sheet", None, None, &Channels::default(), &[], &[], &view),
        models_of(&view),
    ))
}

pub(crate) fn models_of(view: &View) -> BTreeMap<String, Arc<[u8]>> {
    view.models
        .iter()
        .map(|(url, model)| (url.clone(), model.0.clone()))
        .collect()
}

/// The `scene` and `frame` messages a session's viewers get. It numbers the frames, and gives
/// each LED its mean current since the frame before. `sent` is how much of each serial port's text
/// it has sent, and `lines` how many network lines.
#[derive(Default)]
pub struct Feed {
    seq: u64,
    /// What the last frame showed. Its time, LEDs and currents are where the next means begin.
    last: Option<Sample>,
    /// Each LED's current in the last frame.
    led_a: Vec<f64>,
    /// How much of each port's text it has sent, in the session's order.
    sent: Vec<Sent>,
    /// Index of the next network line to send.
    lines: u64,
    /// The scene just opened. The next network lines replace what a page shows, unless none
    /// has been sent yet.
    lines_opened: bool,
}

/// How much of one serial port's text the viewers have.
#[derive(Clone, Copy, Default)]
struct Sent {
    /// Absolute UTF-8 index of the next byte to send.
    end: u64,
    /// The scene just opened. The next text replaces what a page shows, unless nothing has
    /// been sent yet and the new log still starts at byte 0.
    opened: bool,
}

impl Feed {
    /// What a viewer that joins gets: the open scene, then a frame of each LED's present
    /// current, so a new viewer never sees a mean over time no viewer watched. The frame carries
    /// the session's current serial text, bounded to [`SERIAL_FRAME`] bytes, and its last
    /// [`NETWORK_FRAME`] network lines, so a joiner starts from the logs the session still has.
    pub fn join(&mut self, live: &Live) -> Vec<Value> {
        self.last = None;
        let serial = live.serial();
        let network = live.network();
        // A joiner is shown the tail the session still has. The shared cursors move to the
        // end of that tail, so the next frame does not send it again.
        self.sent = serial
            .iter()
            .map(|port| Sent {
                end: port.start + port.text.len() as u64,
                opened: false,
            })
            .collect();
        self.lines = network.len();
        self.lines_opened = false;
        let snapshot: Vec<SerialText> = serial.iter().filter_map(serial_snapshot).collect();
        let lines = network_snapshot(&network);
        let mut out: Vec<Value> = live.scene().into_iter().collect();
        if let Some(sample) = live.sample()
            && let Some(mut frame) = self.frame(sample, &serial, &network, None)
        {
            if !snapshot.is_empty() {
                frame["serial"] =
                    serde_json::to_value(snapshot).expect("a serial update serializes");
            }
            if let Some(lines) = lines {
                frame["network"] =
                    serde_json::to_value(lines).expect("a network update serializes");
            }
            out.push(frame);
        }
        out
    }

    /// What every viewer gets after a command ran, a viewer's or a client's: the new scene when
    /// it opened one, then a frame when the circuit shows something new or its serial text
    /// changed. A continuation longer than one frame's cap is several frames, each the next
    /// bytes. Across `open` the next serial text replaces what a page shows, so a page that
    /// missed `scene` still drops the previous scene's text. The first scene's text is an
    /// append, because a page has nothing yet.
    pub fn after(&mut self, live: &Live, reply: &Reply) -> Vec<Value> {
        let mut out = Vec::new();
        if let Data::Opened { .. } = reply.data {
            self.last = None;
            self.note_opened();
            out.extend(live.scene());
        }
        out.extend(self.now(live, None));
        out
    }

    /// The serial and network cursors belong to the scene that just opened.
    fn note_opened(&mut self) {
        for port in &mut self.sent {
            port.opened = true;
        }
        self.lines_opened = true;
    }

    /// The frames of `live` at `now`: one when the circuit shows something new, then one more
    /// for each serial chunk or batch of network lines still unread. `pace` is a `play` tick's.
    pub fn now(&mut self, live: &Live, pace: Option<Pace>) -> Vec<Value> {
        match live.sample() {
            Some(sample) => self.burst(sample, &live.serial(), &live.network(), pace),
            None => Vec::new(),
        }
    }

    /// What every viewer gets where a tick is broken off: the frame of a switch that moved since
    /// the last one, so a press shows at once. Everything else waits for the tick's own frame.
    pub fn moved(&mut self, live: &Live) -> Vec<Value> {
        match &self.last {
            Some(last) if live.switches().is_some_and(|now| now != last.switches) => {
                self.now(live, None)
            }
            _ => Vec::new(),
        }
    }

    /// Every frame [`Feed::frame`] would send for this sample, so a continuation longer than
    /// [`SERIAL_FRAME`] bytes or [`NETWORK_FRAME`] lines arrives whole, one chunk a frame.
    /// Later chunks keep the first frame's LED means.
    pub fn burst(
        &mut self,
        mut sample: Sample,
        serial: &[PortText<'_>],
        network: &NetworkLines,
        pace: Option<Pace>,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        while let Some(frame) = self.frame(sample.clone(), serial, network, pace) {
            sample.mid_tick = true;
            let unread = |(port, sent): (&PortText<'_>, &Sent)| {
                port.start + port.text.len() as u64 > sent.end
            };
            let pending = serial.iter().zip(&self.sent).any(unread) || self.lines < network.len();
            out.push(frame);
            if !pending {
                break;
            }
        }
        out
    }

    /// The `frame` message for `sample`, or `None` when it shows what the last one did and
    /// `serial` is still the text the previous frame ended on and no network line is new. An
    /// LED's current is its mean since the last frame, or its present current when no time
    /// passed. In the middle of a tick it is the last frame's again, and the means go on to the
    /// tick's end, so a command there changes none of them. `serial` is the text of each of the
    /// session's serial ports. `network` is every network line since `open`. The frame carries at
    /// most [`SERIAL_FRAME`] unread bytes of each port and [`NETWORK_FRAME`] unread lines.
    /// [`Feed::burst`] sends the rest.
    pub fn frame(
        &mut self,
        mut sample: Sample,
        serial: &[PortText<'_>],
        network: &NetworkLines,
        pace: Option<Pace>,
    ) -> Option<Value> {
        let t_ps = sample.t_ps;
        let mid_tick = std::mem::take(&mut sample.mid_tick);
        if let Some(last) = self.last.as_ref().filter(|_| mid_tick) {
            sample.t_ps = last.t_ps;
            sample.leds.clone_from(&last.leds);
            // Currents a viewer began to show within the tick begin here.
            let begins = |currents: &Option<Currents>| currents.as_ref().map(|c| c.from_ps);
            if begins(&sample.currents) == begins(&last.currents) {
                sample.currents.clone_from(&last.currents);
            }
        }
        self.sent.resize(serial.len(), Sent::default());
        let update: Vec<SerialText> = serial
            .iter()
            .zip(&mut self.sent)
            .filter_map(|(port, sent)| serial_update(sent, port))
            .collect();
        let lines = network_update(&mut self.lines, &mut self.lines_opened, network);
        if update.is_empty() && lines.is_none() && self.last.as_ref() == Some(&sample) {
            return None;
        }
        let led_a: Vec<f64> = match &self.last {
            Some(_) if mid_tick => self.led_a.clone(),
            Some(last) if sample.t_ps > last.t_ps && last.leds.len() == sample.leds.len() => {
                let span = (sample.t_ps - last.t_ps) as f64;
                sample
                    .leds
                    .iter()
                    .zip(&last.leds)
                    .map(|((_, now), (_, before))| (now - before) / span)
                    .collect()
            }
            _ => sample.leds.iter().map(|(i, _)| *i).collect(),
        };
        let light: Vec<f64> = sample.screens.iter().map(|glass| glass.light).collect();
        let wrong: Vec<bool> = sample.screens.iter().map(|glass| glass.wrong).collect();
        let frame = FrameMessage {
            r#type: FrameTag::Tag,
            seq: self.seq,
            t_ps,
            state: sample.state,
            pins: &sample.pins,
            led_a: &led_a,
            switches: &sample.switches,
            pixel_rgb: &sample.pixels,
            horn_deg: (!sample.horns.is_empty()).then_some(sample.horns.as_slice()),
            screens: screens(self.last.as_ref(), &sample),
            screen_light: (!light.is_empty()).then_some(light.as_slice()),
            screen_wrong: wrong.contains(&true).then_some(wrong.as_slice()),
            world: (!sample.world.is_empty()).then_some(sample.world.as_slice()),
            params: (!sample.params.is_empty()).then_some(sample.params.as_slice()),
            ratio: pace.map(|pace| pace.ratio),
            currents: (sample.currents.as_ref()).and_then(|now| {
                let last = self.last.as_ref().and_then(|last| last.currents.as_ref());
                CurrentsNow::of(last, now)
            }),
            diagnostics: sample.diagnostics,
            warning: sample.warning.as_ref(),
            fault: sample.fault.as_deref(),
            serial: update,
            network: lines,
        };
        let frame = serde_json::to_value(frame).expect("a frame serializes");
        self.seq += 1;
        self.led_a = led_a;
        self.last = Some(sample);
        Some(frame)
    }
}

/// Each screen of `sample` whose pixels differ from the ones `last` holds, or every screen when
/// there is no last sample to tell. A new light alone sends no pixels. `None` when the scene has
/// no screen or none changed.
fn screens(last: Option<&Sample>, sample: &Sample) -> Option<Vec<Option<ScreenImage>>> {
    let before = last
        .map(|last| &last.screens)
        .filter(|before| before.len() == sample.screens.len());
    let images: Vec<Option<ScreenImage>> = sample
        .screens
        .iter()
        .enumerate()
        .map(|(k, glass)| {
            let same = before.is_some_and(|before| before[k].same_pixels(glass));
            (!same).then(|| ScreenImage::of(glass))
        })
        .collect();
    images.iter().any(Option::is_some).then_some(images)
}

/// The text of `port` a frame should carry. `start` is where its text starts, which the session
/// records as it trims, and `end` is the absolute index of the next byte to send. What is new is
/// the text past `end`. Nothing here is decided by comparing the two strings: a repeated line is
/// also a prefix of itself, so the shortest matching drop is not the drop that happened. When
/// `end` falls outside the retained text, bytes the viewer never received are already gone, and
/// this frame replaces the page with the tail and says so.
fn serial_update(sent: &mut Sent, port: &PortText<'_>) -> Option<SerialText> {
    let Sent { end, opened } = sent;
    let &PortText { text, start, .. } = port;
    let abs_end = start + text.len() as u64;
    if std::mem::take(opened) {
        // The first scene starts with nothing sent and its log at byte 0, so that text is an
        // append. Any later scene, or a log that already dropped bytes, replaces the page.
        if *end != 0 || start != 0 {
            return Some(replaced(end, port));
        }
    }
    if *end < start || *end > abs_end {
        return Some(replaced(end, port));
    }
    if *end == abs_end {
        return None;
    }
    let piece = utf8_prefix(&text[(*end - start) as usize..], SERIAL_FRAME);
    let from = *end;
    *end = from + piece.len() as u64;
    Some(SerialText {
        r#ref: port.part.to_string(),
        port: port.port.to_string(),
        from,
        text: piece.to_string(),
        replace: None,
        trimmed: None,
    })
}

/// `port`'s text from its first byte, one frame's worth, as a replacement. `start` above 0 means
/// bytes before this text were trimmed, including bytes a viewer never received.
fn replaced(end: &mut u64, port: &PortText<'_>) -> SerialText {
    let piece = utf8_prefix(port.text, SERIAL_FRAME);
    *end = port.start + piece.len() as u64;
    SerialText {
        r#ref: port.part.to_string(),
        port: port.port.to_string(),
        from: port.start,
        text: piece.to_string(),
        replace: Some(true),
        trimmed: (port.start > 0).then_some(true),
    }
}

/// The network lines a frame should carry. `sent` is the index of the next line to send. A
/// scene that just opened replaces what a page shows, unless no line was sent before it.
fn network_update(
    sent: &mut u64,
    opened: &mut bool,
    network: &NetworkLines,
) -> Option<NetworkText> {
    let total = network.len();
    let replace = (std::mem::take(opened) && *sent != 0) || *sent > total;
    if replace {
        *sent = 0;
    } else if *sent == total {
        return None;
    }
    let from = *sent;
    let to = total.min(from + NETWORK_FRAME);
    *sent = to;
    Some(NetworkText {
        from,
        lines: network_lines(network, from, to),
        replace: replace.then_some(true),
        trimmed: None,
    })
}

/// The last [`NETWORK_FRAME`] lines, as a viewer that has seen nothing should show them.
/// Absent when there are none.
fn network_snapshot(network: &NetworkLines) -> Option<NetworkText> {
    let total = network.len();
    if total == 0 {
        return None;
    }
    let from = total.saturating_sub(NETWORK_FRAME);
    Some(NetworkText {
        from,
        lines: network_lines(network, from, total),
        replace: Some(true),
        trimmed: (from > 0).then_some(true),
    })
}

/// Lines `from` up to `to`, each cut to [`NETWORK_LINE`] bytes.
fn network_lines(network: &NetworkLines, from: u64, to: u64) -> Vec<NetworkLine> {
    network
        .range(from, to)
        .map(|(t_ps, text)| NetworkLine {
            t_ps,
            text: if text.len() <= NETWORK_LINE {
                text.to_string()
            } else {
                format!("{}…", utf8_prefix(text, NETWORK_LINE - '…'.len_utf8()))
            },
        })
        .collect()
}

/// The text of `port` a viewer that has seen nothing should show. All of it when it fits in one
/// frame, otherwise its last [`SERIAL_FRAME`] bytes and `trimmed`.
fn serial_snapshot(port: &PortText<'_>) -> Option<SerialText> {
    if port.text.is_empty() {
        return None;
    }
    let text = utf8_suffix(port.text, SERIAL_FRAME).to_string();
    let from = port.start + (port.text.len() - text.len()) as u64;
    Some(SerialText {
        r#ref: port.part.to_string(),
        port: port.port.to_string(),
        from,
        text,
        replace: Some(true),
        trimmed: (from > 0).then_some(true),
    })
}

/// The start of `text`, at most `max` bytes, on a character boundary.
fn utf8_prefix(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The end of `text`, at most `max` bytes, on a character boundary.
fn utf8_suffix(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    #[test]
    fn a_viewer_s_command_parses_as_the_cli_s() {
        let (id, press) = command(r#"{"id": 7, "cmd": "press", "ref": "@btn1"}"#);
        assert_eq!(id, Some(7));
        assert_eq!(
            press.unwrap(),
            Command::parse("press @btn1", Path::new(""))
                .unwrap()
                .unwrap()
        );
        let (_, play) = command(r#"{"id": 8, "cmd": "play"}"#);
        assert_eq!(play.unwrap(), Command::Play);
        let (_, step) = command(r#"{"id": 9, "cmd": "step", "ref": "1ms"}"#);
        assert_eq!(
            step.unwrap_err().message,
            "`step` is not a command a viewer sends"
        );
        let (_, unnamed) = command(r#"{"id": 10, "cmd": "press", "ref": "btn1"}"#);
        assert_eq!(unnamed.unwrap_err().code, Code::Usage);
        let (_, set) = command(r#"{"id": 12, "cmd": "set", "quantity": "light", "value": 50}"#);
        assert_eq!(
            set.unwrap(),
            Command::parse("set light 50", Path::new(""))
                .unwrap()
                .unwrap()
        );
        let (_, dark) = command(r#"{"id": 13, "cmd": "set", "quantity": "light", "value": "0"}"#);
        assert_eq!(
            dark.unwrap(),
            Command::parse("set light 0", Path::new(""))
                .unwrap()
                .unwrap()
        );
        let (none, garbled) = command("press");
        assert_eq!(none, None);
        assert_eq!(
            garbled.unwrap_err().message,
            "a viewer's command is not JSON"
        );
    }

    fn paused() -> Sample {
        Sample {
            mid_tick: false,
            t_ps: 0,
            state: FrameState::Paused,
            pins: vec![],
            leds: vec![],
            switches: vec![],
            pixels: vec![],
            horns: vec![],
            screens: vec![],
            world: vec![],
            params: vec![],
            currents: None,
            diagnostics: 0,
            warning: None,
            fault: None,
        }
    }

    fn port(text: &str, start: u64) -> [PortText<'_>; 1] {
        [PortText {
            part: "nano",
            port: "USART0",
            text,
            start,
        }]
    }

    #[test]
    fn serial_text_arrives_once_and_a_shorter_log_replaces_it() {
        let mut feed = Feed::default();
        let sample = paused();
        let bare = feed
            .frame(sample.clone(), &port("", 0), &NetworkLines::default(), None)
            .unwrap();
        assert!(bare.get("serial").is_none(), "{bare}");

        let first = feed
            .frame(
                sample.clone(),
                &port("ab", 0),
                &NetworkLines::default(),
                None,
            )
            .unwrap();
        assert_eq!(
            first["serial"],
            json!([{ "ref": "nano", "port": "USART0", "from": 0, "text": "ab" }])
        );
        assert!(
            feed.frame(
                sample.clone(),
                &port("ab", 0),
                &NetworkLines::default(),
                None
            )
            .is_none()
        );

        let next = feed
            .frame(
                sample.clone(),
                &port("abcd", 0),
                &NetworkLines::default(),
                None,
            )
            .unwrap();
        assert_eq!(
            next["serial"],
            json!([{ "ref": "nano", "port": "USART0", "from": 2, "text": "cd" }])
        );
        assert_eq!(next["seq"], first["seq"].as_u64().unwrap() + 1);

        let shrunk = feed
            .frame(
                sample.clone(),
                &port("ab", 0),
                &NetworkLines::default(),
                None,
            )
            .unwrap();
        assert_eq!(
            shrunk["serial"],
            json!([{ "ref": "nano", "port": "USART0", "from": 0, "text": "ab", "replace": true }])
        );

        let mut long = "é".repeat(3000);
        long.push('z');
        feed.note_opened();
        let frames = feed.burst(
            sample.clone(),
            &port(&long, 0),
            &NetworkLines::default(),
            None,
        );
        let mut got = String::new();
        for (index, frame) in frames.iter().enumerate() {
            let serial = &frame["serial"][0];
            let piece = serial["text"].as_str().unwrap();
            assert!(piece.len() <= SERIAL_FRAME, "{}", piece.len());
            if index == 0 {
                assert_eq!(serial["replace"], true);
                assert_eq!(serial["from"], 0);
                assert!(piece.starts_with('é'), "{piece}");
            } else {
                assert!(serial.get("replace").is_none(), "{serial}");
                assert_eq!(serial["from"], got.len() as u64);
            }
            got.push_str(piece);
        }
        assert_eq!(got, long);

        let more = feed.burst(
            sample.clone(),
            &port(&format!("{long}!"), 0),
            &NetworkLines::default(),
            None,
        );
        assert_eq!(more.len(), 1, "{more:?}");
        assert_eq!(
            more[0]["serial"],
            json!([{ "ref": "nano", "port": "USART0", "from": long.len() as u64, "text": "!" }])
        );

        let cleared = feed
            .frame(sample, &port("", 0), &NetworkLines::default(), None)
            .unwrap();
        assert_eq!(
            cleared["serial"],
            json!([{ "ref": "nano", "port": "USART0", "from": 0, "text": "", "replace": true }])
        );
    }

    #[test]
    fn a_joined_view_of_a_long_log_is_the_tail_and_says_what_was_left_out() {
        let log = format!("{}z", "é".repeat(3000));
        let view = serial_snapshot(&port(&log, 0)[0]).unwrap();
        assert_eq!(view.replace, Some(true));
        assert_eq!(view.trimmed, Some(true));
        assert!(view.text.len() <= SERIAL_FRAME, "{}", view.text.len());
        assert!(log.ends_with(&view.text), "{}", view.text);
        assert_eq!(view.from as usize + view.text.len(), log.len());
        assert!(view.text.starts_with('é'), "{}", view.text);

        let short = serial_snapshot(&port("light 1\r\n", 0)[0]).unwrap();
        assert_eq!(short.from, 0);
        assert_eq!(short.text, "light 1\r\n");
        assert_eq!(short.replace, Some(true));
        assert_eq!(short.trimmed, None);
        assert!(serial_snapshot(&port("", 0)[0]).is_none());
    }

    #[test]
    fn two_ports_each_continue_their_own_text() {
        let both = |left, right| {
            let [mut a] = port(left, 0);
            let [mut b] = port(right, 0);
            (a.part, b.part) = ("left", "right");
            [a, b]
        };
        let mut feed = Feed::default();
        let none = NetworkLines::default();
        let first = feed.burst(paused(), &both("he", ""), &none, None);
        assert_eq!(
            first[0]["serial"],
            json!([{ "ref": "left", "port": "USART0", "from": 0, "text": "he" }])
        );
        let next = feed.burst(paused(), &both("hello", "wor"), &none, None);
        assert_eq!(
            next[0]["serial"],
            json!([
                { "ref": "left", "port": "USART0", "from": 2, "text": "llo" },
                { "ref": "right", "port": "USART0", "from": 0, "text": "wor" },
            ])
        );
        assert!(
            feed.burst(paused(), &both("hello", "wor"), &none, None)
                .is_empty()
        );
    }

    fn lines(count: u64) -> Vec<(u64, String)> {
        (0..count)
            .map(|k| (k * 1000, format!("line {k}")))
            .collect()
    }

    #[test]
    fn network_lines_arrive_once_in_batches_and_a_new_scene_replaces_them() {
        let mut feed = Feed::default();
        let sample = paused();
        let bare = feed
            .frame(sample.clone(), &[], &NetworkLines::default(), None)
            .unwrap();
        assert!(bare.get("network").is_none(), "{bare}");

        let two = lines(2);
        let first = feed
            .frame(sample.clone(), &[], &NetworkLines::of(&two), None)
            .unwrap();
        assert_eq!(
            first["network"],
            json!({ "from": 0, "lines": [
                { "t_ps": 0, "text": "line 0" },
                { "t_ps": 1000, "text": "line 1" },
            ] })
        );
        assert!(
            (feed.frame(sample.clone(), &[], &NetworkLines::of(&two), None)).is_none(),
            "no new line and nothing else new sends nothing"
        );

        let many = lines(2 + 300);
        let frames = feed.burst(sample.clone(), &[], &NetworkLines::of(&many), None);
        assert_eq!(frames.len(), 2, "300 new lines are 256 and then 44");
        assert_eq!(frames[0]["network"]["from"], 2);
        assert_eq!(frames[0]["network"]["lines"].as_array().unwrap().len(), 256);
        assert_eq!(frames[1]["network"]["from"], 258);
        assert_eq!(frames[1]["network"]["lines"].as_array().unwrap().len(), 44);
        assert!(frames.iter().all(|f| f["network"].get("replace").is_none()));

        feed.note_opened();
        let opened = feed
            .frame(sample.clone(), &[], &NetworkLines::default(), None)
            .unwrap();
        assert_eq!(
            opened["network"],
            json!({ "from": 0, "lines": [], "replace": true }),
            "a new scene with no lines yet clears what the page shows"
        );
        feed.note_opened();
        let after = feed
            .frame(sample, &[], &NetworkLines::of(&two), None)
            .unwrap();
        assert_eq!(
            after["network"]["lines"].as_array().unwrap().len(),
            2,
            "nothing was sent since the last replace, so the new scene's lines append"
        );
        assert!(after["network"].get("replace").is_none());
    }

    #[test]
    fn a_joined_view_of_the_network_is_its_last_lines_and_a_long_line_is_cut() {
        let mut many = lines(300);
        many.push((300_000, format!("mqtt broker pub big {}", "é".repeat(1000))));
        let snapshot = network_snapshot(&NetworkLines::of(&many)).unwrap();
        assert_eq!(snapshot.from, 301 - 256);
        assert_eq!(snapshot.lines.len(), 256);
        assert_eq!(
            (snapshot.replace, snapshot.trimmed),
            (Some(true), Some(true))
        );
        let long = &snapshot.lines.last().unwrap().text;
        assert!(long.len() <= NETWORK_LINE && long.ends_with('…'), "{long}");
        assert!(long.starts_with("mqtt broker pub big éé"));

        let few = lines(3);
        let snapshot = network_snapshot(&NetworkLines::of(&few)).unwrap();
        assert_eq!((snapshot.from, snapshot.lines.len()), (0, 3));
        assert_eq!(snapshot.trimmed, None);
        assert!(network_snapshot(&NetworkLines::default()).is_none());
    }

    /// Glasses that share their pixels show the same, so a new light alone sends no pixels and
    /// the new light.
    #[test]
    fn a_screen_sends_pixels_only_for_new_ones_and_its_light_on_every_frame() {
        let mut feed = Feed::default();
        let glass = Glass {
            kind: "st77916",
            width: 1,
            height: 2,
            rgba: vec![0; 8].into(),
            light: 1.0,
            wrong: false,
        };
        let first = Sample {
            screens: vec![glass.clone()],
            ..paused()
        };
        feed.frame(first.clone(), &[], &NetworkLines::default(), None)
            .unwrap();
        let dimmed = Sample {
            t_ps: 1,
            screens: vec![Glass {
                light: 0.3,
                ..glass
            }],
            ..first
        };
        let frame = feed
            .frame(dimmed.clone(), &[], &NetworkLines::default(), None)
            .unwrap();
        assert!(frame.get("screens").is_none(), "{frame}");
        assert_eq!(frame["screen_light"], json!([0.3]));
        assert!(frame.get("screen_wrong").is_none(), "{frame}");
        let mut wrong = dimmed.clone();
        assert!(
            feed.frame(dimmed, &[], &NetworkLines::default(), None)
                .is_none()
        );
        wrong.screens[0].wrong = true;
        let frame = feed
            .frame(wrong, &[], &NetworkLines::default(), None)
            .unwrap();
        assert!(frame.get("screens").is_none(), "{frame}");
        assert_eq!(frame["screen_wrong"], json!([true]));
    }

    #[test]
    fn base64_matches_rfc_4648_test_vectors() {
        for (text, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(text.as_bytes()), encoded, "{text}");
        }
    }
}
