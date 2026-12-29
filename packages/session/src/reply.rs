//! What a command answers: the session's time and state, the command's data, and an error
//! with its fix when it failed. Text by default, one JSON envelope with `--json`.

use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use orbe_engine::diagnostic::{
    Group, SupplyLoad, significant, significant_ps, significant_text, sustained_text, while_it_is,
};
use orbe_engine::netlist::Average;
use orbe_engine::world::Quantity;
use orbe_scene::{Rank, Text};

use crate::condition::Unit;

/// A command's reply: the envelope `orbe <command> --json` prints. `data` is what the command
/// returned, and is absent for a command with nothing to return.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(rename = "Reply"))]
pub(crate) struct Envelope<'a> {
    session: &'a str,
    /// The session's time, in ms.
    t_ms: f64,
    state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
    #[serde(flatten)]
    outcome: Outcome<'a>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(untagged)]
enum Outcome<'a> {
    Done {
        ok: Bool<true>,
    },
    Refused {
        ok: Bool<false>,
        error: ReplyError<'a>,
    },
}

/// A refused command's error, as the CLI prints it: `error[<code>]: <message>`, then the hint.
#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
struct ReplyError<'a> {
    code: &'a str,
    message: &'a str,
    /// Empty when there is none.
    hint: &'a str,
}

/// The JSON `true` or `false`, as a type, so an envelope's `ok` says which outcome it has.
struct Bool<const B: bool>;

impl<const B: bool> Serialize for Bool<B> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bool(B)
    }
}

#[cfg(test)]
impl<const B: bool> schemars::JsonSchema for Bool<B> {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> std::borrow::Cow<'static, str> {
        B.to_string().into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "const": B })
    }
}

/// A reply's wire form, for a session process and its client, is its serde form. `json` is
/// the envelope a person or an agent reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub session: String,
    pub t_ps: u64,
    pub state: State,
    pub data: Data,
    pub error: Option<Error>,
    /// Set by the client when `open` starts again after a crash. Absent on the wire.
    #[serde(default, skip)]
    pub previous_crash: Option<String>,
    /// Simulated time over wall time, when a session's `step`, or its `play` up to a `pause`,
    /// ran below real time. Wall time is not a result, so `text` and `json` leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pace: Option<f64>,
}

/// The session's state in a reply. `closed` is a session with no scene open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// No session is open.
    Closed,
    Paused,
    /// Time runs at real speed, since a `play`.
    Playing,
    /// The session reached its 2-hour stop.
    Stopped,
    Faulted,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Closed => "closed",
            State::Paused => "paused",
            State::Playing => "playing",
            State::Stopped => "stopped",
            State::Faulted => "faulted",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Error {
    pub code: Code,
    pub message: String,
    pub hint: String,
}

impl Error {
    pub fn new(code: Code, message: impl Into<String>, hint: impl Into<String>) -> Error {
        Error {
            code,
            message: message.into(),
            hint: hint.into(),
        }
    }

    /// The refusal for a path that is not a scene file. `open` and `check` both use it.
    pub fn missing_scene(scene: &Path) -> Error {
        Error::new(
            Code::IoError,
            format!("no scene file at {}", scene.display()),
            "write the scene, or name its path",
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Code {
    Usage,
    IoError,
    NoSession,
    SceneInvalid,
    PartMissing,
    FirmwareMissing,
    UnknownRef,
    /// The ref has no reading, level or unit the condition needs.
    NoReading,
    ExpectFailed,
    UntilTimeout,
    Faulted,
    /// The run reached something orbe does not run, such as an instruction it does not decode.
    /// The engine stopped, and the build may be right.
    Stopped,
    /// The engine's `Rejected`.
    Ended,
    NotSettable,
    WrongSetting,
    Value,
    PastStop,
    NoChange,
    /// A step that reached its wall-time budget.
    StepTimeout,
    /// A step its caller stopped between two slices.
    Cancelled,
    /// The session's process ended without closing.
    SessionCrashed,
    /// A session another version of orbe started.
    VersionMismatch,
    /// The engine refused to open the netlist, with its diagnostic's code.
    Engine(String),
}

impl Code {
    /// The code `open` and `check` share for one scene's findings. `part_missing` or
    /// `firmware_missing` when every finding has that code, otherwise `scene_invalid`.
    /// No findings is `scene_invalid`.
    pub fn for_findings<'a>(codes: impl IntoIterator<Item = &'a str>) -> Self {
        let part = orbe_scene::Code::PartMissing.as_str();
        let firmware = orbe_scene::Code::FirmwareMissing.as_str();
        let mut found = None;
        for code in codes {
            match found {
                None => found = Some(code),
                Some(same) if same == code => {}
                Some(_) => return Code::SceneInvalid,
            }
        }
        match found {
            Some(code) if code == part => Code::PartMissing,
            Some(code) if code == firmware => Code::FirmwareMissing,
            _ => Code::SceneInvalid,
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Code::Usage => "usage",
            Code::IoError => "io_error",
            Code::NoSession => "no_session",
            Code::SceneInvalid => "scene_invalid",
            Code::PartMissing => "part_missing",
            Code::FirmwareMissing => "firmware_missing",
            Code::UnknownRef => "unknown_ref",
            Code::NoReading => "no_reading",
            Code::ExpectFailed => "expect_failed",
            Code::UntilTimeout => "until_timeout",
            Code::Faulted => "faulted",
            Code::Stopped => "stopped",
            Code::Ended => "ended",
            Code::NotSettable => "not_settable",
            Code::WrongSetting => "wrong_setting",
            Code::Value => "value",
            Code::PastStop => "past_stop",
            Code::NoChange => "no_change",
            Code::StepTimeout => "step_timeout",
            Code::Cancelled => "cancelled",
            Code::SessionCrashed => "session_crashed",
            Code::VersionMismatch => "version_mismatch",
            Code::Engine(code) => code,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Data {
    None,
    Opened {
        scene: String,
        parts: Vec<String>,
        engine_parts: usize,
        nets: usize,
        diagnostics: Vec<Diagnostic>,
        /// Each world quantity a part reads that the scene does not set.
        made_up: Vec<orbe_scene::MadeUp>,
        /// What the run simplifies, one sentence each, which `orbe sheet --only bench` lists
        /// after a test.
        not_checked: Vec<String>,
        /// What the run simplifies only once a bus runs as records, which no run has done at
        /// open, such as an I2C bus whose I2C hardware the firmware has yet to start.
        once_records: Vec<String>,
    },
    /// The findings `orbe check` reports, for an `open` it refused, or the build problems and
    /// doubts it reports, for a scene the engine could not start.
    Invalid(Vec<Finding>),
    Closed {
        at_ps: u64,
        /// What the session saw, counted as the build verdict counts it, such as
        /// `1 problem, 1 accepted`.
        saw: String,
    },
    /// `play` or `pause`: whether time runs now. `pause` also carries what `play` held, when
    /// anything was. `from_ps` on that list is where the held stretch started.
    Paced {
        playing: bool,
        played: Option<Stepped>,
    },
    /// A viewer's address. `viewers` is how many were already connected,
    /// so `open --headed` does not count the browser it is about to open.
    Viewer {
        url: String,
        viewers: usize,
    },
    /// `render`'s picture: the file it wrote, its size, the view, where the camera stood, and
    /// what did not draw as the scene says.
    Rendered {
        file: String,
        width: usize,
        height: usize,
        view: String,
        camera: Value,
        notes: Vec<String>,
    },
    Landed {
        target: String,
        pressed: bool,
        landed_ps: u64,
    },
    /// A touch controller's finger from `landed_ps` on: down at `(x, y)`, or lifted from there.
    Touched {
        target: String,
        x: u16,
        y: u16,
        down: bool,
        landed_ps: u64,
    },
    /// A world quantity's value from `landed_ps` on, in its unit. `already` is set when that
    /// value was already in force from the landing on, whether or not later steps were dropped.
    /// It is left out of the JSON when false. When that change has not landed yet, `landed_ps`
    /// is its time. `dropped` is how many later scheduled steps of this quantity the set
    /// removed, left out when none.
    Set {
        quantity: Quantity,
        value: f64,
        landed_ps: u64,
        #[serde(default, skip_serializing_if = "is_false")]
        already: bool,
        #[serde(default, skip_serializing_if = "is_zero")]
        dropped: u32,
    },
    /// A part's live param from `landed_ps` on, in the param's unit, such as `pot1.position`.
    /// `already` is as on `Set`.
    SetParam {
        target: String,
        value: f64,
        unit: String,
        #[serde(default, skip_serializing_if = "is_false")]
        is_bool: bool,
        landed_ps: u64,
        #[serde(default, skip_serializing_if = "is_false")]
        already: bool,
    },
    /// A world quantity as it stands at the session's time.
    World {
        quantity: Quantity,
        value: f64,
    },
    /// `get @sd.card log.csv`: that file of the card `target`, with its bytes.
    File {
        target: String,
        file: CardFile,
    },
    /// `get --out` of the card `target`: how many files it wrote, their bytes, and where.
    Taken {
        target: String,
        files: usize,
        bytes: u64,
        wrote: String,
    },
    /// What `get network` or a path below it reads: the text the CLI prints and its JSON.
    Network {
        path: String,
        text: String,
        value: Value,
    },
    /// A `set` of the network's access point, from `at_ps` on.
    SetNetwork {
        path: String,
        value: String,
        at_ps: u64,
    },
    /// The broker published `payload` on `topic` at `at_ps`, with the retain flag when
    /// `retain` is set.
    Published {
        topic: String,
        payload: String,
        retain: bool,
        at_ps: u64,
    },
    Got(Got),
    /// The text of each serial port asked for that has sent a byte.
    Serial(Vec<PortSerial>),
    Stepped(Stepped),
    Snapshot(Snapshot),
    Checked(Check),
}

/// One `orbe check` finding, placed at its file, line and column.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub code: String,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub message: String,
    pub hint: String,
    /// It is a warning the reader gave, not why it refused the scene.
    #[serde(default)]
    pub warning: bool,
}

impl Finding {
    pub fn new(d: orbe_scene::Diagnostic) -> Finding {
        Finding {
            code: d.code.as_str().to_string(),
            file: d.file,
            line: d.line,
            column: d.column,
            message: d.message,
            hint: d.hint,
            warning: d.code.severity() == "warning",
        }
    }
}

/// `orbe check`'s own form: `scene.jsonc:4:23: error[part_missing]: ...` and its hint.
impl Finding {
    fn text(&self) -> Text {
        let severity = if self.warning { "warning" } else { "error" };
        let said = format!("{severity}[{}]: {}", self.code, self.message);
        let place = format!("{}:{}:{}", self.file, self.line, self.column);
        let rank = Rank::of(severity, Group::of(&self.code));
        let whole = format!("{place}: {said}\n  hint: {}", self.hint);
        Text::finding(rank, said, whole)
    }
}

/// An engine diagnostic: its code and the engine's JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: String,
    pub json: Value,
    /// The engine refs it came from, which tell apart two warnings the scene names alike, such
    /// as two chips' supply pins on one board pin. Never printed.
    #[serde(skip)]
    pub source: String,
}

impl Diagnostic {
    /// `diagnostic` with the engine's own names.
    pub fn new(diagnostic: &orbe_engine::diagnostic::Diagnostic) -> Diagnostic {
        Diagnostic::named(diagnostic, &|r| r.to_string())
    }

    /// `diagnostic` with each ref named by `namer`, and each time in ms or s, in its message,
    /// its `refs` and its `data`. `t_ps` and each `*_ps` field become `t_ms` and `*_ms`.
    pub fn named(
        diagnostic: &orbe_engine::diagnostic::Diagnostic,
        namer: &dyn Fn(&orbe_engine::name::Ref) -> String,
    ) -> Diagnostic {
        let code = diagnostic.code().to_string();
        let mut json = serde_json::to_value(diagnostic).unwrap_or_default();
        if json["message"].is_string() {
            json["message"] = diagnostic.message_in(namer, &t).into();
            json["message"] = shown_message(&code, &json).into();
        }
        if json["refs"].is_array() {
            json["refs"] = names(diagnostic.refs().iter().map(namer)).into();
        }
        in_ms(&mut json);
        let source = diagnostic
            .refs()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        Diagnostic { code, json, source }
    }

    pub fn text(&self) -> Text {
        let refs = self.json["refs"].as_array().into_iter().flatten();
        let names: Vec<&str> = refs.filter_map(Value::as_str).collect();
        self.finding(self.whole(), &names.join(", "))
    }

    /// `whole`, a line of this warning, as a finding on `names`.
    fn finding(&self, whole: String, names: &str) -> Text {
        let rank = match self.accepted() {
            Some(_) => Rank::Accepted,
            None => Rank::of(self.severity(), self.group()),
        };
        let names = if names.is_empty() {
            self.message()
        } else {
            names
        };
        Text::finding(rank, format!("{} {names}", self.label()), whole)
    }

    fn severity(&self) -> &str {
        self.json["severity"].as_str().unwrap_or("warning")
    }

    /// `warning[rating.voltage]`, with `accepted` before it when something accepts it.
    fn label(&self) -> String {
        let accepted = if self.accepted().is_some() {
            "accepted "
        } else {
            ""
        };
        format!("{accepted}{}[{}]", self.severity(), self.code)
    }

    /// Its label and message, then its fix, its odds and its first sign when it has them.
    fn whole(&self) -> String {
        let mut text = format!("{} {}", self.label(), self.message())
            .trim_end()
            .to_string();
        if let Some(margin) = self.margin() {
            text.push_str(&format!("\n    fix: {}", fix_text(margin)));
            if let Some(odds) = margin["odds"].as_str() {
                text.push_str(&format!("\n    odds: {odds}"));
            }
            if let Some(sign) = margin["first_sign"].as_str() {
                text.push_str(&format!("\n    first sign: {sign}"));
            }
        }
        text
    }

    /// What a maker does about a margin warning, `{fix, size, part, odds, first_sign}`, as
    /// [`margin_json`] gives it. `None` for a warning in another group.
    pub fn margin(&self) -> Option<&Value> {
        self.json.get("margin").filter(|value| value.is_object())
    }

    /// The code's group, which says how a test and the build verdict judge it.
    pub fn group(&self) -> Option<orbe_engine::diagnostic::Group> {
        let data = &self.json["data"];
        if data["operating_supply"] == true || data["pulled_up"] == true {
            return Some(orbe_engine::diagnostic::Group::Margin);
        }
        orbe_engine::diagnostic::Group::of_rule(&self.code, self.rule())
    }

    /// The rule of its code it broke, such as `init_wait` for `chip.protocol`. `None` for a code
    /// no rule splits.
    pub fn rule(&self) -> Option<&str> {
        if orbe_engine::diagnostic::rules(&self.code).is_empty() {
            return None;
        }
        self.json["data"]["rule"].as_str()
    }

    /// A sustained rating over now whose filter has not crossed: notice of a warning that
    /// comes if the reading holds, not a warning yet.
    pub fn notice(&self) -> bool {
        self.json["data"]["now"] == true
    }

    /// What tells one warning from another, however often it lists: its code, the rule or the
    /// feature it names, the engine refs it is about, and whether it is a rating over now, a
    /// sustained one or a peak one.
    pub(crate) fn key(&self) -> (&str, &str, &str, bool, bool) {
        let data = &self.json["data"];
        let sustained = data["average"].is_string();
        (
            &self.code,
            self.about(),
            &self.source,
            self.notice(),
            sustained,
        )
    }

    /// This warning among `later` ones of its scene. Its rule can have changed by then, as when
    /// a MOSFET that nothing drives starts to carry a real load. A stack that ran over the
    /// sketch's data can have gone on under the RAM, which `chip.stack_overflow` tells.
    pub(crate) fn latest<'a>(&self, later: &'a [Diagnostic]) -> Option<&'a Diagnostic> {
        let (code, _, source, notice, sustained) = self.key();
        (later.iter().find(|d| d.key() == self.key())).or_else(|| {
            later.iter().find(|d| {
                let (c, _, s, n, u) = d.key();
                (c, s, n, u) == (code, source, notice, sustained)
                    || (code == DATA_OVERWRITTEN && (c, s) == ("chip.stack_overflow", source))
            })
        })
    }

    /// The rule its `data` names, or the feature of a `chip.unmodeled_feature`, or the kind of a
    /// `chip.crashed`, or `input_range` of an op-amp input past its range, or
    /// `operating_supply` of a supply over its operating maximum, or `pulled_up` of a module's
    /// supply that only pull-ups lift, or nothing.
    pub fn about(&self) -> &str {
        let data = &self.json["data"];
        let kind = (self.code == "chip.crashed").then(|| data["kind"].as_str());
        (data["rule"].as_str())
            .or(data["feature"].as_str())
            .or(kind.flatten())
            .or((data["input_range"] == true).then_some("input_range"))
            .or((data["operating_supply"] == true).then_some("operating_supply"))
            .or((data["pulled_up"] == true).then_some("pulled_up"))
            .unwrap_or_default()
    }

    /// Who accepted it and why, as `{"by": "part" | "scene", "name", "why"}`, with the part's
    /// id for a part's own. `None` when nothing did.
    pub fn accepted(&self) -> Option<&Value> {
        self.json.get("accepted").filter(|value| value.is_object())
    }

    /// The scene accepted it, as a build choice, which keeps a verdict from reading clean. A
    /// part's accept of its own design does not.
    pub fn accepted_by_scene(&self) -> bool {
        self.accepted().is_some_and(|by| by["by"] == "scene")
    }

    /// A test's `expect warning` line asked for it.
    pub fn expected(&self) -> bool {
        self.json["expected"] == true
    }

    /// Its message, with no code.
    pub fn message(&self) -> &str {
        self.json["message"].as_str().unwrap_or_default()
    }

    /// Found while time ran, as opposed to a static warning `open` reports, which has no time.
    pub fn runtime(&self) -> bool {
        !self.json["t_ms"].is_null() || self.json["severity"] == "error"
    }

    /// The message with `name`, the first ref's scene name, taken out, so the same warning on
    /// several copies of a part reads the same, and with a mark for its time, which
    /// [`grouped`] prints beside each copy. A message with several times keeps them all, since
    /// one beside a copy would not say which it is. An accepted warning never reads the same as
    /// one nothing accepted.
    fn shape(&self) -> (String, Option<String>, Option<String>) {
        let (message, time) = match untimed(self.message()) {
            (message, mut times) if times.len() == 1 => (message, times.pop()),
            _ => (self.message().to_string(), None),
        };
        let message = if self.accepted().is_some() {
            format!("\u{3}{message}")
        } else {
            message
        };
        let message = message.as_str();
        let first = self.json["refs"][0]
            .as_str()
            .filter(|name| !name.is_empty());
        match first {
            Some(name) if message.contains(name) => (
                format!("{}\u{0}{}", self.code, message.replace(name, "\u{1}")),
                Some(name.to_string()),
                time,
            ),
            _ => (format!("{}\u{0}{message}", self.code), None, time),
        }
    }
}

/// Each name in `shown`, once. A chip pin's net can reach several scene pins, which a message
/// joins as `nano.5V, nano.D10` and `refs` lists apart.
fn names(shown: impl Iterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for one in shown {
        for name in one.split(", ") {
            if !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// `message` with each time, such as `1.5ms` or `2s`, as one mark, and the times.
fn untimed(message: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(message.len());
    let mut times = Vec::new();
    let mut rest = message;
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        let before = &rest[..start];
        let after_start = &rest[start..];
        let digits = after_start
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(after_start.len());
        let tail = &after_start[digits..];
        let unit = ["ms", "s"].into_iter().find(|u| {
            tail.strip_prefix(u)
                .is_some_and(|end| !end.starts_with(|c: char| c.is_alphanumeric()))
        });
        let word_start = before.chars().last().is_none_or(|c| !c.is_alphanumeric());
        out.push_str(before);
        match unit {
            Some(unit) if word_start => {
                out.push('\u{2}');
                times.push(after_start[..digits + unit.len()].to_string());
                rest = &tail[unit.len()..];
            }
            _ => {
                out.push_str(&after_start[..digits]);
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    (out, times)
}

/// Each `*_ps` field, at any depth, as `*_ms` in ms.
fn in_ms(value: &mut Value) {
    match value {
        Value::Object(map) => {
            let keys: Vec<String> = map.keys().cloned().collect();
            for key in keys {
                let Some(stem) = key.strip_suffix("_ps") else {
                    if let Some(inner) = map.get_mut(&key) {
                        in_ms(inner);
                    }
                    continue;
                };
                let Some(old) = map.remove(&key) else {
                    continue;
                };
                let new = match old.as_u64() {
                    Some(ps) => json!(crate::duration::ms_value(ps)),
                    None => old,
                };
                map.insert(format!("{stem}_ms"), new);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(in_ms),
        _ => {}
    }
}

/// Findings as they print, each `<line>\n  hint: <hint>`, with a hint several share said once,
/// after the last finding that gives it.
pub fn hinted_once(mut found: Vec<Text>) -> Vec<Text> {
    let hint = |text: &Text| text.as_str().find("\n  hint: ");
    for index in 0..found.len() {
        let Some(at) = hint(&found[index]) else {
            continue;
        };
        let own = &found[index].as_str()[at..];
        let again = |later: &Text| hint(later).is_some_and(|at| later.as_str()[at..] == *own);
        if found[index + 1..].iter().any(again) {
            found[index].truncate(at);
        }
    }
    found
}

/// A held reading close to a part's limit, the engine's `near` mark, in scene names and ms:
/// `{code, limit, refs, reading, value, unit, share, t_ms, message}`, with `fix` and `inside`
/// beside it. `inside` is true for a reading on a part inside a board, which the build sheet
/// leaves off its bench list. A reading close to a test's own one-sided threshold takes the
/// same shape, with `limit` `test` and `test` and `line` naming the `expect` line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NearRead {
    pub json: Value,
}

/// Where a near reading sits, which says who can act on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// On a part inside a board, which the board's own design sets.
    pub inside: bool,
    /// On a pin inside a module that no pin of the scene's parts reaches, such as the output of
    /// the module's own regulator.
    pub module: bool,
    /// On a part inside a board, whether or not the maker's wiring reaches it. The maker cannot
    /// swap that part, so its fix names the supply or the wiring at the board's pin.
    pub board: bool,
}

impl NearRead {
    /// `near` with its refs named by `namer`. `place` says where its part sits, and `card`
    /// gives the card's `margin` entry for the code, when it has one.
    pub fn named(
        near: &orbe_engine::near::Near,
        namer: &dyn Fn(&orbe_engine::name::Ref) -> String,
        place: Place,
        card: Option<&orbe_scene::Margin>,
    ) -> NearRead {
        let mut json = near.json_in(namer);
        if let Some(fields) = json.as_object_mut() {
            fields.remove("ref");
        }
        json["refs"] = names(std::iter::once(namer(&near.subject))).into();
        json["message"] = near.message_in(namer).into();
        json["inside"] = place.inside.into();
        let code = json["code"].as_str().unwrap_or_default().to_string();
        let mut fix = if place.module {
            MODULE_FIX.to_string()
        } else if place.board {
            board_fix(near.limit, near.value)
        } else {
            near_fix(near.limit, near.value)
        };
        // The floor of a part's own voltage is its reverse rating, and no ground has a part in
        // it.
        if near.limit == orbe_engine::near::Limit::VoltageLow
            && matches!(near.subject, orbe_engine::name::Ref::Quantity(..))
        {
            fix = format!(
                "Keep the reverse voltage across it further under its {} V rating, with a lower supply or a part rated for more.",
                number(near.value.abs())
            );
        }
        if !place.module
            && !place.board
            && let Some(margin) = margin_json(&code, card)
            && card.is_some()
        {
            fix.push_str(&format!(" Past it, the fix is: {}", fix_text(&margin)));
        }
        json["fix"] = fix.into();
        in_ms(&mut json);
        NearRead { json }
    }

    /// A reading `seen` close to `threshold`, the one-sided threshold of the `expect` on `line`
    /// of `test`, which reads `label` in `unit`, at `t_ps`, with `share` its margin as a share
    /// of the threshold.
    #[allow(clippy::too_many_arguments)]
    pub fn of_test(
        label: &str,
        expected: &str,
        seen: f64,
        threshold: f64,
        unit: &str,
        share: f64,
        t_ps: u64,
        (test, line): (&str, usize),
    ) -> NearRead {
        let mut json = json!({
            "code": "expect",
            "limit": "test",
            "refs": [label],
            "reading": seen,
            "value": threshold,
            "unit": unit,
            "share": share,
            "t_ps": t_ps,
            "message": format!(
                "{label} read {} {unit}, within {}% of the test's threshold, `expect {expected}` on {test}:{line}",
                number_beside(seen, threshold),
                significant(share * 100.0),
            ),
            "inside": false,
            "fix": format!(
                "It passes. Check the reading on the bench, since a real part's spread may cross the test's threshold of {} {unit}.",
                number_beside(threshold, seen)
            ),
            "test": test,
            "line": line,
        });
        in_ms(&mut json);
        NearRead { json }
    }

    /// Which warning the limit raises, such as `rating.supply_low`, or `expect` for a test's
    /// own threshold.
    pub fn code(&self) -> &str {
        self.json["code"].as_str().unwrap_or_default()
    }

    /// What it is about, in scene names, such as `matrix.VCC`.
    pub fn at(&self) -> String {
        self.json["refs"].to_string()
    }

    /// Whether `other` marks the same limit: the same `expect` line of the same test for a
    /// test's threshold, or the same code, limit and reading for a part's.
    pub fn same(&self, other: &NearRead) -> bool {
        ["code", "limit", "refs", "test", "line"]
            .iter()
            .all(|key| self.json.get(*key) == other.json.get(*key))
    }

    /// Whether it is about a part inside a board.
    pub fn inside(&self) -> bool {
        self.json["inside"] == true
    }

    /// `near matrix.VCC held 4.2 V, ...`.
    pub fn text(&self) -> String {
        format!("near {}", self.json["message"].as_str().unwrap_or_default())
    }

    /// The fix, in a sentence.
    pub fn fix(&self) -> &str {
        self.json["fix"].as_str().unwrap_or_default()
    }
}

/// The fix for a reading on a module's inner pin that no scene pin reaches.
const MODULE_FIX: &str = "The module's own design sets this reading, and no wiring of the build changes it. Check the module on the bench only if it misbehaves.";

/// What a maker does about a reading close to `limit`, whose value there is `value`. The
/// reading is in spec, so each says what to check on the bench, then what to change if the
/// check fails.
fn near_fix(limit: orbe_engine::near::Limit, value: f64) -> String {
    use orbe_engine::near::Limit;
    let at = number(value);
    match limit {
        Limit::Current | Limit::Power => {
            "Lower the load, or use a part rated for more, so the reading stays clear of its rating.".to_string()
        }
        Limit::VoltageHigh => format!(
            "Keep the voltage further under its {at} V rating, with a lower supply or a part rated for more."
        ),
        Limit::OperatingHigh => format!(
            "It runs in spec. Check on the bench that it stays under {at} V, since a supply at the top of its tolerance can pass the part's operating maximum."
        ),
        Limit::VoltageLow => format!(
            "Keep the pin further over its {at} V floor, so nothing pulls it that far under ground."
        ),
        Limit::SupplyMin => format!(
            "It runs in spec. Check on the bench that the supply stays over {at} V under load. If it sags, feed the part from a stiffer supply or with shorter wires."
        ),
        Limit::LogicHigh => format!(
            "It reads high in spec. Check on the bench that the high stays over {at} V, since a weaker driver or a lower supply moves it toward the part's band."
        ),
        Limit::LogicLow => format!(
            "It reads low in spec. Check on the bench that the low stays under {at} V, since a weaker driver or a ground offset moves it toward the part's band."
        ),
        Limit::Edge => edge_fix(orbe_engine::edges::EdgeRule::QuarterGap, value, true),
        Limit::I2cRise => {
            let rule = orbe_engine::edges::I2cMode::of_rise(value).map_or(
                orbe_engine::edges::EdgeRule::QuarterGap,
                orbe_engine::edges::EdgeRule::I2c,
            );
            edge_fix(rule, value, true)
        }
    }
}

/// What a maker does about a line whose edge is held to `limit` seconds by `rule`: one that
/// `passes` only with short wires, or one past its limit.
pub(crate) fn edge_fix(rule: orbe_engine::edges::EdgeRule, limit: f64, passes: bool) -> String {
    use orbe_engine::edges::EdgeRule;
    let at = format!("{} ns", number(limit * 1e9));
    let first = if passes {
        format!(
            "It passes with the wires as built, inside the {at} {}. Keep them short.",
            rule.allows()
        )
    } else {
        format!(
            "Shorten the wires until the edge takes at most the {at} {}.",
            rule.allows()
        )
    };
    let then = match rule {
        EdgeRule::QuarterGap => {
            "If the line must run longer, slow its clock, or drive it harder.".to_string()
        }
        EdgeRule::I2c(mode) => match mode.slower() {
            Some(slower) => format!(
                "If the line must run longer, use a stronger pull-up, or run the bus in {}, which allows {} ns.",
                slower.name(),
                number(slower.rise() * 1e9)
            ),
            None => "If the line must run longer, use a stronger pull-up.".to_string(),
        },
    };
    format!("{first} {then}")
}

/// The margin text for `net.slow_edge` on `edge`, which names the limit it was held to.
pub(crate) fn slow_edge_margin(edge: &orbe_engine::diagnostic::SlowEdge) -> Value {
    json!({
        "fix": edge_fix(edge.rule, edge.limit, false),
        "odds": NO_ODDS,
        "first_sign": "Missed or garbled bits on the bus, which may come and go with wire length, temperature or the parts on it.",
    })
}

/// What orbe says about a margin warning whose part's card gives no `margin` entry for it.
/// Each holds for any part the code fires on, so it names no part of its own.
const MARGIN_DEFAULTS: &[(&str, &str, &str)] = &[
    (
        "chip.input_level",
        "Drive the pin at a level the part's sheet guarantees, below its low or above its high, such as through a buffer or level shifter on the part's own supply.",
        "Missed or wrong data on that pin, which may come and go with temperature, supply or wire length.",
    ),
    (
        "rating.supply_low",
        "Power the part from a supply at or above the minimum its sheet gives.",
        "Resets, garbled readings or a part that stops answering, often only while the supply sags under load.",
    ),
    (
        "chip.supply_low",
        "Power the part from a supply that stays at or above the minimum its sheet gives while it works.",
        "A move that stalls or falls short, or a bus cycle the part drops, often only while the supply sags under load.",
    ),
    (
        DATA_OVERWRITTEN,
        "Use less RAM, such as smaller arrays, or fixed text in flash with `F(\"...\")`.",
        "Garbled text, wrong values, or a sketch that hangs or starts over.",
    ),
];

/// What a maker does about a reading close to `limit` on a part inside a board, whose value
/// there is `value`. The maker cannot change the board's own parts, only the supply or the
/// wiring at the board's pin, so each fix names those.
fn board_fix(limit: orbe_engine::near::Limit, value: f64) -> String {
    use orbe_engine::near::Limit;
    let at = number(value);
    match limit {
        Limit::Current | Limit::Power => {
            "Draw less from this board pin, such as by moving a load to its own supply, so the reading stays clear of the board's rating.".to_string()
        }
        // A supply under its rated maximum can still be over the operating one.
        Limit::VoltageHigh => format!(
            "Check on the bench that the supply at this board pin stays under {at} V. If it runs higher, feed the pin from a lower supply."
        ),
        Limit::OperatingHigh => format!(
            "It runs in spec. Check on the bench that the supply at this board pin stays under {at} V. If it runs higher, feed the pin from a lower supply."
        ),
        Limit::VoltageLow => format!(
            "Keep the board pin further over its {at} V floor, so nothing wired to it pulls it that far under ground."
        ),
        Limit::SupplyMin => format!(
            "It runs in spec. Check on the bench that the supply at this board pin stays over {at} V under load. If it sags, feed the pin from a stiffer supply or with shorter wires."
        ),
        Limit::LogicHigh | Limit::LogicLow | Limit::Edge | Limit::I2cRise => {
            near_fix(limit, value)
        }
    }
}

/// The code of a sketch that overwrote its own data. It has happened by the time it warns, so it
/// has no odds.
const DATA_OVERWRITTEN: &str = "chip.data_overwritten";

/// What the warning says when no source gives odds.
pub const NO_ODDS: &str = "orbe has no data on how often this fails";

/// The margin text for a warning with `code`: the card's `margin` entry for it, or orbe's own
/// for the code. `None` for a code outside the margin group.
pub fn margin_json(code: &str, card: Option<&orbe_scene::Margin>) -> Option<Value> {
    if orbe_engine::diagnostic::Group::of(code) != Some(orbe_engine::diagnostic::Group::Margin) {
        return None;
    }
    if let Some(card) = card {
        let mut value = json!({
            "fix": card.fix,
            "size": card.size,
            "odds": card.odds.as_deref().unwrap_or(NO_ODDS),
            "first_sign": card.first_sign,
        });
        if let Some(part) = &card.part {
            value["part"] = part.clone().into();
        }
        if let Some(source) = &card.source {
            value["source"] = source.clone();
        }
        return Some(value);
    }
    let (_, fix, first_sign) = MARGIN_DEFAULTS.iter().find(|(c, ..)| *c == code)?;
    let mut margin = json!({ "fix": fix, "first_sign": first_sign });
    if code != DATA_OVERWRITTEN {
        margin["odds"] = NO_ODDS.into();
    }
    Some(margin)
}

/// The margin text for a `net.undriven` that broke `rule`. `None` for a rule that is a build
/// problem.
pub(crate) fn undriven_margin(rule: orbe_engine::diagnostic::UndrivenRule) -> Option<Value> {
    use orbe_engine::diagnostic::UndrivenRule;
    let (fix, first_sign) = match rule {
        UndrivenRule::GateLightLoad => (
            "Put a resistor, such as 10 kohm, from the gate to the level that turns the transistor off.",
            "A load that comes on or flickers while nothing drives the gate, such as at power-on.",
        ),
        UndrivenRule::AnalogRead => (
            "Wire the pin to what the sketch measures. Accept the warning where the sketch wants noise, such as to seed `random`.",
            "Readings that drift, and change when a hand comes near.",
        ),
        UndrivenRule::Gate | UndrivenRule::ClockedInput | UndrivenRule::AnalogReference => {
            return None;
        }
    };
    Some(json!({ "fix": fix, "odds": NO_ODDS, "first_sign": first_sign }))
}

/// The margin text for a `chip.protocol` that broke `rule`. `None` for a rule that is a build
/// problem, which is all but the contrast knob.
pub(crate) fn protocol_margin(rule: &orbe_engine::diagnostic::ProtocolRule) -> Option<Value> {
    (*rule == orbe_engine::diagnostic::ProtocolRule::ContrastKnob).then(|| {
        json!({
            "fix": "Turn the contrast knob toward VSS until the characters show.",
            "odds": NO_ODDS,
            "first_sign": "A lit screen with no characters.",
        })
    })
}

/// The margin text for a supply over `max`, the top of its part's operating range in V, and
/// under its absolute maximum.
pub(crate) fn operating_supply_margin(max: f64) -> Value {
    json!({
        "fix": format!(
            "Feed this pin from a supply that stays at or under {} V. A fresh battery pack gives more than its nominal voltage.",
            number(max)
        ),
        "odds": NO_ODDS,
        "first_sign": "Resets or wrong readings that come and go, or a part that runs warm.",
    })
}

/// The margin text for a module's own supply, or a pin that follows it, that only pull-ups lift
/// past its maximum.
pub(crate) fn pulled_up_margin() -> Value {
    json!({
        "fix": "Turn off the pull-ups to the higher voltage, or move them to the module's own supply.",
        "odds": NO_ODDS,
        "first_sign": "A module that stops answering after it slept, or a screen that stays dark or shows stray dots.",
    })
}

/// The fix as a line says it, with its size when the card gives one, such as
/// `(small) Buffer DIN through ahct125-dip14.`
pub fn fix_text(margin: &Value) -> String {
    let fix = margin["fix"].as_str().unwrap_or_default();
    match margin["size"].as_str() {
        Some(size) => format!("({size}) {fix}"),
        None => fix.to_string(),
    }
}

/// Diagnostics with the same warning on several copies of a part, such as `matrix.m0` to
/// `matrix.m3`, as one line: the first one's, with the other copies named after its own, as
/// in `matrix.m0, and likewise matrix.m1 to m3, draws`. A copy that warned for another time has
/// its own time beside it, as in `matrix.CLK, and likewise matrix.DIN (0.4ms), held 3.3 V at
/// 0.2ms`. The same pin's warning with another time is a line of its own. One entry for each diagnostic, `None`
/// for each one a line before already says.
pub fn grouped(diagnostics: &[&Diagnostic]) -> Vec<Option<Text>> {
    struct Group {
        shape: String,
        /// Each copy's name and time, the first one's first.
        copies: Vec<(String, Option<String>)>,
        index: usize,
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut out: Vec<Option<Text>> = Vec::with_capacity(diagnostics.len());
    for (index, d) in diagnostics.iter().enumerate() {
        let (shape, name, time) = d.shape();
        let Some(name) = name else {
            out.push(Some(d.text()));
            continue;
        };
        let copy = (name, time);
        let same: Vec<usize> = (0..groups.len())
            .filter(|&g| groups[g].shape == shape)
            .collect();
        if same.iter().any(|&g| groups[g].copies.contains(&copy)) {
            out.push(None);
        } else if let Some(&g) = same
            .iter()
            .find(|&&g| groups[g].copies.iter().all(|(name, _)| *name != copy.0))
        {
            groups[g].copies.push(copy);
            out.push(None);
        } else {
            out.push(Some(d.text()));
            groups.push(Group {
                shape,
                copies: vec![copy],
                index,
            });
        }
    }
    for group in groups {
        let (first, at) = &group.copies[0];
        let others: Vec<String> = group.copies[1..]
            .iter()
            .map(|(name, time)| match time {
                Some(time) if Some(time) != at.as_ref() => format!("{name} ({time})"),
                _ => name.clone(),
            })
            .collect();
        if !others.is_empty() {
            let named = format!("{first}, and likewise {}", copies(&others));
            let whole = diagnostics[group.index].whole();
            let whole = whole.replacen(first, &format!("{named},"), 1);
            let line = diagnostics[group.index].finding(whole, &named);
            out[group.index] = Some(line.said(group.copies.len()));
        }
    }
    out
}

/// `matrix.m0, matrix.m1 and matrix.m2`, or `led0 to led7` for a numbered run.
fn copies(names: &[String]) -> String {
    let split = |name: &str| {
        let digits = name.len() - name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (stem, number) = name.split_at(name.len() - digits);
        (stem.to_string(), number.parse::<u64>().ok())
    };
    let parts: Vec<(String, Option<u64>)> = names.iter().map(|n| split(n)).collect();
    let run = parts.len() > 2
        && parts
            .iter()
            .all(|(stem, n)| *stem == parts[0].0 && n.is_some())
        && parts.windows(2).all(|w| w[1].1 == w[0].1.map(|n| n + 1));
    if run {
        let last = parts[parts.len() - 1].1.expect("a numbered run");
        let short = names[names.len() - 1]
            .rsplit('.')
            .next()
            .unwrap_or(&names[names.len() - 1])
            .to_string();
        let short = if short.ends_with(&last.to_string()) {
            short
        } else {
            last.to_string()
        };
        return format!("{} to {short}", names[0]);
    }
    match names {
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Got {
    pub target: String,
    pub value: Reading,
    /// The note of each simplification of the run that affects this reading.
    pub notes: Vec<String>,
}

/// An LED's state from its average forward current. `lit` is above the part's `lit` reading,
/// `dim` above its `dim` reading, and `off` at or below that.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Light {
    Lit,
    Dim,
    Off,
}

impl Light {
    pub fn as_str(self) -> &'static str {
        match self {
            Light::Lit => "lit",
            Light::Dim => "dim",
            Light::Off => "off",
        }
    }

    /// Strictly above each threshold, so a current exactly on one stays in the lower state.
    pub fn from_average(amperes: f64, lit: f64, dim: f64) -> Light {
        if amperes > lit {
            Light::Lit
        } else if amperes > dim {
            Light::Dim
        } else {
            Light::Off
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Reading {
    /// A pin: the chip's logic level when a chip pin shares its net, and its voltage.
    Pin {
        level: Option<Level>,
        v: f64,
    },
    Quantity {
        unit: Unit,
        value: f64,
    },
    /// An LED's average forward current, and the span it covers.
    Brightness {
        value: f64,
        over_ps: u64,
    },
    /// The colours an addressable LED part last latched.
    Color(Colors),
    /// What a screen part's glass shows now.
    Screen(Screen),
    /// The two visible 16-character lines on a character LCD's glass.
    Text(LcdText),
    /// Whether a character LCD's backlight is lit.
    Backlight(bool),
    /// What an SD card holds.
    Card(CardFiles),
    /// A live param's value, in the param's unit as the part file writes it, such as `1`.
    Param {
        unit: String,
        value: f64,
        #[serde(default, skip_serializing_if = "is_false")]
        is_bool: bool,
    },
    /// What a 7-segment part shows: `0` to `9`, `blank`, or `segments a,b`.
    Shown(String),
    /// A board's Wi-Fi link: connected when it is associated, holds its keys and has an
    /// address, with the access point's name, the address and the signal it hears.
    Wifi {
        connected: bool,
        ap: Option<String>,
        ip: Option<String>,
        rssi: Option<i8>,
    },
    /// A board's address on the network, `None` when it has none.
    Address(Option<String>),
    /// A part: its light state and brightness when it states them, its colours when it latches
    /// them, its relay contact when it states one, and each engine quantity.
    Part {
        state: Option<Light>,
        brightness: Option<(f64, u64)>,
        color: Option<Colors>,
        /// `Some` when the part's contact reading is closed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contact: Option<bool>,
        quantities: Vec<(String, Unit, f64)>,
    },
}

/// What an SD card holds, whether or not it is in its socket.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CardFiles {
    pub inserted: bool,
    /// Each folder ahead of what it holds.
    pub files: Vec<CardFile>,
    /// Why the files do not read, such as after a write that was cut off.
    pub trouble: Option<String>,
}

/// A file or a folder on an SD card, by its path there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CardFile {
    pub path: String,
    pub folder: bool,
    pub size: u32,
    /// Its bytes in hex, for `get` of one file that is not too long to print.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hex: Option<String>,
}

impl CardFile {
    /// The bytes `hex` holds.
    pub fn bytes(&self) -> Option<Vec<u8>> {
        let digit = |d: u8| char::from(d).to_digit(16);
        let (pairs, []) = self.hex.as_ref()?.as_bytes().as_chunks::<2>() else {
            return None;
        };
        (pairs.iter())
            .map(|&[high, low]| Some((digit(high)? << 4 | digit(low)?) as u8))
            .collect()
    }

    fn text(&self) -> String {
        if self.folder {
            format!("{}/", self.path)
        } else {
            format!("{} {} bytes", self.path, self.size)
        }
    }
}

impl CardFiles {
    /// `in, 2 files`.
    fn brief(&self) -> String {
        let place = if self.inserted { "in" } else { "out" };
        match &self.trouble {
            Some(trouble) => format!("{place}, {trouble}"),
            None => {
                let files = self.files.iter().filter(|file| !file.folder).count();
                let s = if files == 1 { "" } else { "s" };
                format!("{place}, {files} file{s}")
            }
        }
    }

    fn text(&self) -> String {
        let files = self.files.iter().map(|file| format!("\n  {}", file.text()));
        self.brief() + &files.collect::<String>()
    }

    fn json(&self) -> Value {
        let files = self
            .files
            .iter()
            .map(|file| json!({ "path": file.path, "folder": file.folder, "bytes": file.size }));
        let mut body = json!({
            "state": if self.inserted { "in" } else { "out" },
            "files": files.collect::<Vec<_>>(),
        });
        if let Some(trouble) = &self.trouble {
            body["trouble"] = json!(trouble);
        }
        body
    }
}

/// What an addressable LED part last latched: one `[red, green, blue]` per LED, LED 0 first, and
/// when. `latched_ps` is `None` before the first latch or after power loss, while every LED shows
/// black.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Colors {
    pub leds: Vec<[u8; 3]>,
    pub latched_ps: Option<u64>,
}

impl Colors {
    fn rgb([r, g, b]: [u8; 3]) -> String {
        format!("rgb({r},{g},{b})")
    }

    fn led_json([r, g, b]: [u8; 3]) -> serde_json::Map<String, Value> {
        let mut map = serde_json::Map::new();
        map.insert("r".into(), json!(r));
        map.insert("g".into(), json!(g));
        map.insert("b".into(), json!(b));
        map
    }

    /// One LED's `r`, `g` and `b`, or a chain's `leds`, each with those, and `latched_ps`.
    fn json(&self) -> Value {
        let mut map = match self.leds.as_slice() {
            [one] => Colors::led_json(*one),
            leds => {
                let mut map = serde_json::Map::new();
                let leds: Vec<Value> = leds
                    .iter()
                    .map(|&rgb| Value::Object(Colors::led_json(rgb)))
                    .collect();
                map.insert("leds".into(), Value::Array(leds));
                map
            }
        };
        map.insert("latched_ms".into(), json!(ms(self.latched_ps)));
        Value::Object(map)
    }

    /// `rgb(255,0,0) latched at 12.5ms`, each LED's colour in chain order, or `rgb(0,0,0) not
    /// latched yet`.
    pub fn text(&self) -> String {
        let mut words: Vec<String> = self.leds.iter().map(|&rgb| Colors::rgb(rgb)).collect();
        words.push(match self.latched_ps {
            Some(ps) => format!("latched at {}", t(ps)),
            None => "not latched yet".to_string(),
        });
        words.join(" ")
    }
}

/// What a screen's glass shows: its controller kind, its size, whether it shows anything,
/// how many pixels are lit, and each row of pixels as text, `#` lit and `.` dark, top row
/// first. `settings` holds the controller's named settings, such as its contrast.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub kind: String,
    pub width: u16,
    pub height: u16,
    pub on: bool,
    pub lit: usize,
    pub rows: Vec<String>,
    /// Per-dot average forward current in amperes (`height` rows × `width` columns), for LED
    /// matrices (`max7219`). Absent on screens without per-dot current readings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<Vec<Vec<f64>>>,
    pub settings: Vec<(String, u32)>,
    /// Each pixel of the glass, when `get --out` asks for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels: Option<Glass565>,
}

/// A screen's glass, `width` by `height` pixels, each as four hex digits of RGB565, rows top to
/// bottom, and `----` for a pixel off a round glass.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Glass565 {
    pub width: u16,
    pub height: u16,
    pub hex: String,
}

/// A screen with at most this many pixels, such as a 32x8 LED matrix, prints its rows by
/// default.
const INLINE_PIXELS: usize = 512;

impl Screen {
    /// Whether the rows print without `--art`.
    fn inline(&self) -> bool {
        usize::from(self.width) * usize::from(self.height) <= INLINE_PIXELS
    }

    fn json(&self, show: &Show) -> Value {
        self.json_rows(show.art || self.inline())
    }

    /// The glass, with its rows only when `rows` is true.
    fn json_rows(&self, rows: bool) -> Value {
        let mut map = serde_json::Map::new();
        map.insert("kind".into(), json!(self.kind));
        map.insert("width".into(), json!(self.width));
        map.insert("height".into(), json!(self.height));
        map.insert("on".into(), json!(self.on));
        map.insert("lit".into(), json!(self.lit));
        if rows {
            map.insert("rows".into(), json!(self.rows));
            if let Some(brightness) = &self.brightness {
                map.insert("brightness".into(), json!(brightness));
            }
        }
        map.insert(
            "settings".into(),
            Value::Object(
                self.settings
                    .iter()
                    .map(|(k, v)| (k.clone(), json!(v)))
                    .collect(),
            ),
        );
        Value::Object(map)
    }

    /// `ssd1306 128x64 on, 412 pixels lit`.
    pub fn brief(&self) -> String {
        let mut out = format!(
            "{} {}x{} {}, {} pixels lit",
            self.kind,
            self.width,
            self.height,
            if self.on { "on" } else { "off" },
            self.lit
        );
        if let Some(brightness) = &self.brightness {
            let max_a = brightness.iter().flatten().copied().fold(0.0_f64, f64::max);
            if max_a > 0.0 {
                let _ = write!(out, ", {}/dot", current(max_a));
            }
        }
        out
    }

    /// The brief line, then each row when the screen is small or `--art` asks, or how to see it.
    pub fn text(&self, show: &Show) -> String {
        let mut text = self.brief();
        if show.art || self.inline() {
            for row in &self.rows {
                text.push('\n');
                text.push_str(row);
            }
        } else {
            text.push_str("\n  `--out <file>.png` writes it, and `--art` prints it as text");
        }
        text
    }
}

/// The two visible 16-character lines on a character LCD's glass, after display shift.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LcdText {
    pub lines: [String; 2],
    pub on: bool,
    pub backlight: bool,
}

impl LcdText {
    fn json(&self) -> Value {
        json!({
            "lines": self.lines,
            "on": self.on,
            "backlight": self.backlight,
        })
    }

    pub fn text(&self) -> String {
        format!("{}\n{}", self.lines[0], self.lines[1])
    }

    pub fn brief(&self) -> String {
        let a = self.lines[0].trim_end();
        let b = self.lines[1].trim_end();
        if a.is_empty() && b.is_empty() {
            "blank".to_string()
        } else {
            format!("{a:?} / {b:?}")
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Low,
    High,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Low => "low",
            Level::High => "high",
        }
    }
}

/// What a reply shows beyond its default, from the client's flags.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Show {
    /// `--edges`: the raw pin edges a step ran, every pin's when the list is empty, or only
    /// the named pins', such as `nano.D13`.
    pub edges: Option<Vec<String>>,
    /// `--art`: a screen's rows as text.
    pub art: bool,
}

impl Show {
    /// Whether `--edges` lists `pin`'s edges.
    fn lists(&self, pin: &str) -> bool {
        self.edges.as_ref().is_some_and(|pins| {
            pins.is_empty() || pins.iter().any(|p| p.trim_start_matches('@') == pin)
        })
    }
}

/// How many edges one pin made in a step, and its level after the last.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgeCount {
    pub pin: String,
    pub count: usize,
    pub level: Level,
    /// The sketch drove the pin and nothing is wired to it.
    #[serde(default)]
    pub unwired: bool,
}

/// A pin inside a board or module, such as `nano.mcu.PB5`, as opposed to a scene pin such as
/// `nano.D13`.
pub(crate) fn inner_pin(pin: &str) -> bool {
    pin.matches('.').count() > 1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stepped {
    pub from_ps: u64,
    pub met: Option<Met>,
    /// What the step did: serial, LEDs, warnings and the network, in time order. Raw pin
    /// edges are apart, in `edges`.
    pub changes: Vec<Change>,
    /// Changes left out of `changes`: those past [`crate::EVENTS`], and each return of a
    /// warning `play` held between its first listing and its latest.
    pub more: usize,
    /// The raw pin edges, up to [`crate::EDGES`], each one once.
    pub edges: Vec<Change>,
    /// Edges left out of `edges`.
    pub edges_more: usize,
    /// Every pin's edges, counted.
    pub edge_counts: Vec<EdgeCount>,
    /// `--until`'s condition as it stood at the end.
    pub check: Option<Check>,
    /// Each simulated LED at the end of the step, apart from `changes`, so a fade that stays
    /// in one state still shows its brightness.
    pub leds: Vec<LedRead>,
    /// Each held reading that came close to a limit and no earlier reply listed.
    pub near: Vec<NearRead>,
    /// `--chip-time`: where the time of each CPU went.
    #[serde(default)]
    pub chip_time: Option<Vec<ChipTime>>,
}

/// Where the time of one CPU went in a step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChipTime {
    /// The board, such as `nano`, with the core of a chip that has two.
    pub cpu: String,
    /// Why it names no function, such as no ELF beside the firmware.
    pub unnamed: Option<String>,
    /// Each function of the sketch with the libraries it calls, then waiting and the rest, the
    /// largest first. Each moment counts once, so the shares add up to 1.
    pub shares: Vec<ChipShare>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChipShare {
    pub name: String,
    pub share: f64,
    /// What it spent its share in: the calls it makes, and `itself`. The largest first.
    pub within: Vec<(String, f64)>,
}

/// The lines a CPU's list prints, and the least share a line or a part of one has.
const CHIP_LINES: usize = 8;
const CHIP_LEAST: f64 = 0.01;

impl ChipTime {
    fn write_text(&self, out: &mut Text) {
        if let Some(why) = &self.unnamed {
            let _ = write!(out, "\n  chip time of {}: {why}", self.cpu);
            return;
        }
        let _ = write!(
            out,
            "\n  chip time of {}, each function with the library code it calls:",
            self.cpu
        );
        let shown = |share: &&ChipShare| share.share >= CHIP_LEAST;
        for line in self.shares.iter().filter(shown).take(CHIP_LINES) {
            let _ = write!(out, "\n    {:>3.0}%  {}", line.share * 100.0, line.name);
            let within: Vec<String> = (line.within.iter())
                .filter(|(_, share)| *share >= CHIP_LEAST)
                .take(3)
                .map(|(name, share)| format!("{name} {:.0}%", share * 100.0))
                .collect();
            let alone = within.len() == 1 && within[0].starts_with("itself ");
            if !within.is_empty() && !alone {
                let _ = write!(out, " ({})", within.join(", "));
            }
        }
    }

    fn json(&self) -> Value {
        json!({
            "cpu": self.cpu,
            "unnamed": self.unnamed,
            "shares": self.shares.iter().map(|line| json!({
                "name": line.name,
                "share": line.share,
                "within": line.within.iter()
                    .map(|(name, share)| json!({ "name": name, "share": share }))
                    .collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}

impl Stepped {
    /// The edge counts `show` prints: every scene pin's, and a pin inside a board only when
    /// `--edges` names it or asks for every pin.
    fn counts<'a>(&'a self, show: &'a Show) -> impl Iterator<Item = &'a EdgeCount> {
        self.edge_counts
            .iter()
            .filter(|c| !inner_pin(&c.pin) || show.lists(&c.pin))
    }

    /// The edges `--edges` lists.
    fn listed<'a>(&'a self, show: &'a Show) -> impl Iterator<Item = &'a Change> {
        self.edges.iter().filter(|edge| match edge {
            Change::Edge { pin, .. } => show.lists(pin),
            _ => false,
        })
    }

    /// The LEDs a step shows at its end: each scene part's, and one inside a board only when
    /// the step changed it.
    fn shown_leds(&self) -> impl Iterator<Item = &LedRead> {
        self.leds.iter().filter(|led| {
            !led.part.contains('.')
                || self
                    .changes
                    .iter()
                    .any(|c| matches!(c, Change::Led { part, .. } if *part == led.part))
        })
    }

    fn json(&self, show: &Show) -> Value {
        let (at, by, sent) = match self.met {
            Some(Met::At(ps) | Met::Edge(ps)) => (Some(ps), None, None),
            Some(Met::By(ps)) => (None, Some(ps), None),
            Some(Met::Serial { by_ps, sent_at_ps }) => (None, Some(by_ps), Some(sent_at_ps)),
            None => (None, None, None),
        };
        let mut value = json!({
            "from_ms": ms(self.from_ps),
            "met_at_ms": ms(at),
            "met_by_ms": ms(by),
            "sent_at_ms": ms(sent),
            "changes": self.changes.iter().map(Change::json).collect::<Vec<_>>(),
            "more": self.more,
            "edge_counts": self.counts(show).map(|c| json!({
                "refs": [c.pin],
                "count": c.count,
                "level": c.level.as_str(),
                "unwired": c.unwired,
            })).collect::<Vec<_>>(),
            "leds": self.shown_leds().map(|led| json!({
                "refs": [led.part],
                "state": led.state.as_str(),
                "brightness": led.brightness,
                "over_ms": ms(led.over_ps),
            })).collect::<Vec<_>>(),
        });
        if !self.near.is_empty() {
            value["near"] = self
                .near
                .iter()
                .map(|n| n.json.clone())
                .collect::<Vec<_>>()
                .into();
        }
        if let Some(chips) = &self.chip_time {
            value["chip_time"] = chips.iter().map(ChipTime::json).collect::<Vec<_>>().into();
        }
        if show.edges.is_some() {
            value["edges"] = self
                .listed(show)
                .map(Change::json)
                .collect::<Vec<_>>()
                .into();
            value["edges_more"] = self.edges_more.into();
        }
        if let Some(check) = &self.check {
            value["check"] = check.json();
        }
        value
    }

    fn write_text(&self, out: &mut Text, t_ps: u64, show: &Show) {
        let _ = write!(
            out,
            "t={} (from {})",
            crate::duration::shown_beside(t_ps, self.from_ps),
            t(self.from_ps)
        );
        if let Some(met) = self.met
            && let Some(check) = &self.check
        {
            let _ = write!(out, ", {} ", check.expected);
            let _ = match met {
                Met::At(ps) => write!(out, "at {}", t(ps)),
                Met::Edge(ps) if t_ps > ps => write!(out, "at {}", t(ps)),
                Met::Edge(ps) => write!(out, "at {} (reads show it after that)", t(ps)),
                Met::By(ps) => write!(out, "by {}", t(ps)),
                Met::Serial { by_ps, sent_at_ps } => {
                    write!(
                        out,
                        "by {} (last byte sent from {})",
                        t(by_ps),
                        t(sent_at_ps)
                    )
                }
            };
        }
        let diagnostics: Vec<&Diagnostic> = self
            .changes
            .iter()
            .filter_map(|c| match c {
                Change::Diagnostic { diagnostic, .. } => Some(diagnostic),
                _ => None,
            })
            .collect();
        // A warning shared by several copies of a part prints once, at its first.
        let mut warnings = grouped(&diagnostics).into_iter();
        // One port's text read over several slices in a row prints as one line.
        let mut serial: Vec<Change> = Vec::new();
        for change in &self.changes {
            if matches!(change, Change::Serial { .. }) {
                if !serial.iter_mut().any(|run| run.join(change)) {
                    serial.push(change.clone());
                }
                continue;
            }
            for run in serial.drain(..) {
                let _ = write!(out, "\n  {}", run.text());
            }
            match change {
                Change::Diagnostic { by_ps, .. } => {
                    if let Some(Some(line)) = warnings.next() {
                        let _ = write!(out, "\n  by {} ", t(*by_ps));
                        out.push(&line);
                    }
                }
                change => {
                    let _ = write!(out, "\n  {}", change.text());
                }
            }
        }
        for run in serial {
            let _ = write!(out, "\n  {}", run.text());
        }
        if self.more > 0 {
            let _ = write!(out, "\n  and {} more", self.more);
        }
        // A board's own reading is not the maker's to check, so the text leaves it to `--json`.
        for near in self.near.iter().filter(|n| !n.inside()) {
            let _ = write!(out, "\n  {}", near.text());
        }
        if show.edges.is_some() {
            for edge in self.listed(show) {
                let _ = write!(out, "\n  {}", edge.text());
            }
            if self.edges_more > 0 {
                let _ = write!(out, "\n  and {} more edges", self.edges_more);
            }
        } else {
            let counts: Vec<String> = self
                .counts(show)
                .map(|c| {
                    let unwired = if c.unwired {
                        ", nothing wired to it"
                    } else {
                        ""
                    };
                    format!("{} {} (now {}{unwired})", c.pin, c.count, c.level.as_str())
                })
                .collect();
            if !counts.is_empty() {
                let _ = write!(
                    out,
                    "\n  edges  {}; `--edges` lists them",
                    counts.join(", ")
                );
            }
        }
        for led in self.shown_leds() {
            let _ = write!(
                out,
                "\n  brightness {} {} {} over {}",
                led.part,
                led.state.as_str(),
                current(led.brightness),
                t(led.over_ps)
            );
        }
        for chip in self.chip_time.iter().flatten() {
            chip.write_text(out);
        }
    }
}

/// One LED at the end of a step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LedRead {
    pub part: String,
    pub state: Light,
    pub brightness: f64,
    pub over_ps: u64,
}

/// When `--until`'s condition first held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Met {
    /// The step's start: the read there, the one `get` gives, held, and the step took no time.
    At(u64),
    /// A pin's edge. Reads show it from 1 ps later, where the step ends unless that is past
    /// its timeout or the stop.
    Edge(u64),
    /// The slice end it was read at, for a condition read from the circuit, such as a light
    /// state: it began to hold after the slice before and by then.
    By(u64),
    /// The slice end where the byte that completed the match first reached the session, and
    /// that byte's start bit.
    Serial { by_ps: u64, sent_at_ps: u64 },
}

/// What a step saw. An edge carries the engine's own time, `at_ps`. A light state, a
/// diagnostic and serial text are found at a slice end, so they carry `by_ps`: the change
/// happened after the slice before and by then.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Change {
    Edge {
        at_ps: u64,
        pin: String,
        level: Level,
    },
    Led {
        by_ps: u64,
        part: String,
        state: Light,
        brightness: f64,
        over_ps: u64,
    },
    /// Text one port sent, by the slice end it reached the session at, with the start bit of
    /// its last byte. `part` is the scene's part and `port` the chip's port, such as `USART0`.
    /// `name` is what a line calls them, when the scene has another in doubt.
    Serial {
        by_ps: u64,
        sent_at_ps: u64,
        part: String,
        port: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        text: String,
    },
    Diagnostic {
        by_ps: u64,
        diagnostic: Diagnostic,
    },
    /// What the network did, such as `board joined home`, at the time it did it.
    Network {
        at_ps: u64,
        text: String,
    },
}

/// The text the session keeps of one serial port. `part`, `port` and `name` are
/// [`Change::Serial`]'s.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PortSerial {
    pub part: String,
    pub port: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub text: String,
    /// The bytes of a character held until the rest arrives, which `text` leaves out.
    pub held: usize,
}

impl PortSerial {
    fn json(&self) -> Value {
        json!({ "refs": [self.part], "port": self.port, "text": self.text, "held": self.held })
    }

    /// The word a line of its text starts with, `serial` or `left serial`.
    fn label(&self) -> String {
        serial_label(self.name.as_deref())
    }
}

fn serial_label(name: Option<&str>) -> String {
    match name {
        Some(name) => format!("{name} serial"),
        None => "serial".to_string(),
    }
}

/// What `get serial --out` writes: a port's text as it was sent, each under a line that names
/// it when there is more than one.
pub fn serial_file(ports: &[PortSerial]) -> String {
    if let [port] = ports {
        return port.text.clone();
    }
    let mut out = String::new();
    for port in ports {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        let _ = write!(out, "{}:\n{}", port.label(), port.text);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub scene: String,
    pub parts: Vec<PartState>,
    /// The last lines of each serial port that has sent.
    pub serial: Vec<PortSerial>,
    pub diagnostics: Vec<Diagnostic>,
    /// The note of each simplification of the run that affects a reading it shows, once each.
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartState {
    pub name: String,
    pub ty: String,
    pub value: Option<Reading>,
    /// For a part with no engine part of its own, such as a board, its pins that share a net
    /// with another of the scene's parts.
    pub pins: Vec<(String, Reading)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub passed: bool,
    pub expected: String,
    /// What it read, such as each warning that fails `expect no diagnostics`.
    pub actual: Text,
    /// A passing compare's reading within 10% of its threshold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near: Option<TestNear>,
    /// A failed check's note of each simplification of the run that affects its reading.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// A passing `expect` compare whose reading sits close to its threshold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TestNear {
    pub reading: f64,
    pub threshold: f64,
    pub unit: String,
    /// The margin as a share of the threshold, at most 0.1.
    pub share: f64,
}

/// A time or a span, in ms or s, as [`crate::duration::shown`] writes it.
pub(crate) fn t(ps: u64) -> String {
    crate::duration::shown(ps)
}

/// The time an input landed or an edge fell, exact, since the next command is planned from it.
fn exact(ps: u64) -> String {
    crate::duration::ms_text(ps)
}

/// A time as `--json` gives it, in ms. `None` stays `null`.
fn ms(ps: impl AsPs) -> Option<f64> {
    ps.ps().map(crate::duration::ms_value)
}

/// A time in ps, or none.
trait AsPs {
    fn ps(self) -> Option<u64>;
}

impl AsPs for u64 {
    fn ps(self) -> Option<u64> {
        Some(self)
    }
}

impl AsPs for &u64 {
    fn ps(self) -> Option<u64> {
        Some(*self)
    }
}

impl AsPs for Option<u64> {
    fn ps(self) -> Option<u64> {
        self
    }
}

impl AsPs for &Option<u64> {
    fn ps(self) -> Option<u64> {
        *self
    }
}

/// The note for the bytes of a character the serial holds until the rest arrives.
pub(crate) fn held(bytes: usize) -> Option<String> {
    match bytes {
        0 => None,
        1 => Some("1 byte of a character held until the rest arrives".into()),
        n => Some(format!(
            "{n} bytes of a character held until the rest arrives"
        )),
    }
}

/// `value` to `digits` significant digits.
fn rounded(value: f64, digits: usize) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return value;
    }
    let places = digits.saturating_sub(1);
    format!("{value:.places$e}").parse().unwrap_or(value)
}

/// The most digits that tell two different numbers apart.
const MOST_DIGITS: usize = 17;

/// How many digits text shows `value` with beside `other`, a number it is compared to: three,
/// or as many more as tell the two apart, so a check that fails at `4.5` never shows `4.5`.
fn digits_beside(value: f64, other: f64) -> usize {
    if value == other {
        return 3;
    }
    (3..=MOST_DIGITS)
        .find(|&digits| rounded(value, digits) != rounded(other, digits))
        .unwrap_or(MOST_DIGITS)
}

/// `value` to `digits` significant digits, with no `.0`.
fn number_to(value: f64, digits: usize) -> String {
    let text = format!("{:?}", rounded(value, digits));
    match text.strip_suffix(".0") {
        Some(whole) => whole.to_string(),
        None => text,
    }
}

/// An analog value to three significant digits: `4.62`, `0.00123`, `12300`, `1.23e-13`.
/// `--json` gives the full number.
pub fn number(value: f64) -> String {
    number_to(value, 3)
}

/// [`number`] with as many digits as tell it from `other`, the threshold it is compared to.
pub(crate) fn number_beside(value: f64, other: f64) -> String {
    number_to(value, digits_beside(value, other))
}

/// Text shows a current under this many amperes as zero. `--json` keeps it.
const NO_CURRENT: f64 = 1e-9;

/// The digits of a param's value, which a test sets, so text gives back what it wrote.
const SET_DIGITS: usize = 9;

/// A param's value with its unit, which a fraction, unit `1`, leaves out.
fn with_unit(value: f64, unit: &str) -> String {
    match unit {
        "1" | "" => number_to(value, SET_DIGITS),
        unit => format!("{} {unit}", number_to(value, SET_DIGITS)),
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// A current in A, mA, µA or nA, to three significant digits. Under 1 nA is `0 A`.
pub fn current(amperes: f64) -> String {
    current_to(amperes, 3)
}

/// [`current`] with as many digits as tell it from `other`, the threshold it is compared to.
pub(crate) fn current_beside(amperes: f64, other: f64) -> String {
    current_beside_all(amperes, &[other])
}

/// [`current_beside`] for a current that more than one threshold bounds. One under 1 nA shows
/// in full beside a threshold of a few nA or less, where `0 A` would hide the difference.
pub(crate) fn current_beside_all(amperes: f64, others: &[f64]) -> String {
    let digits = (others.iter())
        .map(|&other| digits_beside(amperes, other))
        .fold(3, usize::max);
    if amperes != 0.0
        && amperes.abs() < NO_CURRENT
        && (others.iter()).any(|&other| other != amperes && other.abs() < 10.0 * NO_CURRENT)
    {
        return format!("{} nA", number_to(amperes / 1e-9, digits));
    }
    current_to(amperes, digits)
}

fn current_to(amperes: f64, digits: usize) -> String {
    if !amperes.is_finite() {
        return format!("{amperes} A");
    }
    if amperes.abs() < NO_CURRENT {
        return "0 A".to_string();
    }
    let sign = if amperes.is_sign_negative() { "-" } else { "" };
    let abs = rounded(amperes.abs(), digits);
    let (prefix, unit) = if abs >= 1.0 {
        (1.0, "A")
    } else if abs >= 1e-3 {
        (1e-3, "mA")
    } else if abs >= 1e-6 {
        (1e-6, "µA")
    } else {
        (1e-9, "nA")
    };
    format!("{sign}{} {unit}", number_to(abs / prefix, digits))
}

/// `amperes` in the unit [`current`] picks, to 3 significant digits in that unit.
fn rated_current(amperes: f64) -> String {
    let abs = amperes.abs();
    let (prefix, unit) = if abs >= 1.0 || abs == 0.0 || !abs.is_finite() {
        (1.0, "A")
    } else if abs >= 1e-3 {
        (1e-3, "mA")
    } else if abs >= 1e-6 {
        (1e-6, "µA")
    } else {
        (1e-9, "nA")
    };
    let sign = if amperes.is_sign_negative() { "-" } else { "" };
    format!("{sign}{} {unit}", significant_text(abs / prefix))
}

fn quantity_text(unit: Unit, value: f64) -> String {
    match unit {
        Unit::Ampere => current(value),
        _ => format!("{} {}", number(value), unit.as_str()),
    }
}

/// A rating message as [`rating_message`] writes it, and a lasted `for … ps` in a duration.
fn shown_message(code: &str, json: &Value) -> String {
    let message = json["message"].as_str().unwrap_or_default();
    if matches!(code, "rating.current" | "rating.power")
        && let Some(text) = rating_message(code, message, json)
    {
        return text;
    }
    if code == "regulator.current_limit"
        && let Some(text) = regulator_limit_message(message, json)
    {
        return text;
    }
    message.to_string()
}

fn regulator_limit_message(message: &str, json: &Value) -> Option<String> {
    let data = &json["data"];
    let limit = data["limit"].as_f64()?;
    let target = data["target"].as_f64()?;
    let current = data["current"].as_f64()?;
    let voltage = data["voltage"].as_f64()?;
    let duration = data["over_ps"]
        .as_u64()
        .filter(|over| *over > 0)
        .map(|over| format!(" for {}", t(over)))
        .unwrap_or_default();
    let end = message.find(" regulator output ")?;
    let head = &message[..end];
    Some(format!(
        "{head} regulator output can give {} at {} V; the circuit asks for more, so it is giving {} and has dropped as low as {} V{duration}",
        rated_current(limit),
        significant_text(target),
        rated_current(current),
        significant_text(voltage),
    ))
}

/// The engine's rating message with currents in [`current`], each value to 3 significant
/// digits, and times as durations. The head, the quantity as the message names it, is kept.
fn rating_message(code: &str, message: &str, json: &Value) -> Option<String> {
    let data = &json["data"];
    let value = |v: f64| {
        if code == "rating.current" {
            rated_current(v)
        } else {
            format!("{} W", significant_text(v))
        }
    };
    let peak = data["peak"].as_f64()?;
    let limit = data["limit"].as_f64()?;
    let sample = data["sample"].as_f64().unwrap_or(peak);
    let duration = data["over_ps"]
        .as_u64()
        .filter(|over| *over > 0)
        .map(|over| format!(" for {}", t(over)))
        .unwrap_or_default();
    let characterized = data["characterized"].as_bool().unwrap_or(false);
    let bound = if characterized {
        format!("beyond the {} load its sheet characterizes", value(limit))
    } else {
        format!("over its {} rating", value(limit))
    };
    let supply = data["supply"].as_str().and_then(SupplyLoad::parse);
    let advice = supply.map_or("", SupplyLoad::advice);
    let rating = format!("{bound}{duration}{advice}");
    let head = [" is ", " averages ", " carries ", " peaks at "]
        .iter()
        .filter_map(|verb| message.find(verb))
        .min()
        .map(|end| &message[..end])?;
    if let Some(held) = data["held_ps"].as_u64() {
        return Some(format!(
            "{head} is {} now, {bound}; it warns if held about {}",
            value(sample),
            t(significant_ps(held))
        ));
    }
    Some(match (data["tau_ps"].as_u64(), data["average"].as_str()) {
        (Some(tau), Some(average)) => {
            let average = if average == "rms" {
                Average::Rms
            } else {
                Average::Mean
            };
            format!(
                "{head} {} with a {} time constant{}, {rating}",
                sustained_text(average, value(peak)),
                t(tau),
                while_it_is(value(sample), value(peak)),
            )
        }
        _ => format!("{head} peaks at {}, {rating}", value(peak)),
    })
}

impl Reading {
    fn json(&self, show: &Show) -> Value {
        match self {
            Reading::Pin { level, v } => {
                json!({ "level": level.map(Level::as_str), "v": v })
            }
            Reading::Quantity { value, .. } => json!(*value),
            Reading::Brightness { value, over_ps } => {
                json!({ "a": *value, "over_ms": ms(over_ps) })
            }
            Reading::Color(colors) => colors.json(),
            Reading::Screen(screen) => screen.json(show),
            Reading::Text(lcd) => lcd.json(),
            Reading::Backlight(on) => json!({ "state": if *on { "lit" } else { "off" }, "on": on }),
            Reading::Shown(text) => json!({ "shown": text }),
            Reading::Card(card) => card.json(),
            Reading::Wifi {
                connected,
                ap,
                ip,
                rssi,
            } => json!({
                "state": if *connected { "connected" } else { "disconnected" },
                "ap": ap,
                "ip": ip,
                "rssi_dbm": rssi,
            }),
            Reading::Address(ip) => json!(ip),
            Reading::Param { value, is_bool, .. } => {
                if *is_bool {
                    json!(*value != 0.0)
                } else {
                    json!(value)
                }
            }
            Reading::Part {
                state,
                brightness,
                color,
                contact,
                quantities,
            } => {
                let mut map = serde_json::Map::new();
                if let Some(closed) = contact {
                    map.insert(
                        "state".into(),
                        json!(if *closed { "closed" } else { "open" }),
                    );
                } else if let Some(state) = state {
                    map.insert("state".into(), json!(state.as_str()));
                }
                if let Some((value, over_ps)) = brightness {
                    map.insert("brightness".into(), json!(*value));
                    map.insert("over_ms".into(), json!(ms(over_ps)));
                }
                if let Some(color) = color {
                    map.insert("color".into(), color.json());
                }
                for (name, _, value) in quantities {
                    map.insert(name.clone(), json!(*value));
                }
                Value::Object(map)
            }
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Reading::Pin { .. } => "pin",
            Reading::Quantity { .. } => "quantity",
            Reading::Brightness { .. } => "brightness",
            Reading::Color(_) => "color",
            Reading::Screen(_) => "screen",
            Reading::Text(_) => "text",
            Reading::Backlight(_) => "backlight",
            Reading::Shown(_) => "shown",
            Reading::Card(_) => "card",
            Reading::Wifi { .. } => "wifi",
            Reading::Address(_) => "address",
            Reading::Param { .. } => "param",
            Reading::Part { .. } => "part",
        }
    }

    /// A snapshot's short form: a pin's level, else its voltage, and a part's state, `i` and brightness.
    fn brief(&self) -> String {
        match self {
            Reading::Pin {
                level: Some(level), ..
            } => level.as_str().to_string(),
            Reading::Pin { level: None, v } => format!("{}V", number(*v)),
            Reading::Screen(screen) => screen.brief(),
            Reading::Text(lcd) => lcd.brief(),
            Reading::Card(card) => card.brief(),
            Reading::Backlight(on) => if *on { "lit" } else { "off" }.to_string(),
            Reading::Quantity { .. }
            | Reading::Brightness { .. }
            | Reading::Color(_)
            | Reading::Shown(_)
            | Reading::Wifi { .. }
            | Reading::Address(_)
            | Reading::Param { .. } => self.text(),
            Reading::Part {
                state,
                brightness,
                color,
                contact,
                quantities,
            } => Reading::Part {
                state: *state,
                brightness: *brightness,
                color: color.clone(),
                contact: *contact,
                quantities: quantities
                    .iter()
                    .filter(|(n, u, _)| {
                        n == "i" || matches!(u, Unit::Degree | Unit::Hertz | Unit::Rpm)
                    })
                    .cloned()
                    .collect(),
            }
            .text(),
        }
    }

    /// `high 4.62 V`, `11.292504388060703 mA`, `lit i=11.292504388060703 mA v=1.93 V brightness=2.2562070877605347 mA over 20ms`,
    /// `rgb(255,0,0) latched at 12.5ms`, `color=rgb(255,0,0) latched at 12.5ms`.
    pub fn text(&self) -> String {
        match self {
            Reading::Pin {
                level: Some(level),
                v,
            } => format!("{} {} V", level.as_str(), number(*v)),
            Reading::Pin { level: None, v } => format!("{} V", number(*v)),
            Reading::Quantity { unit, value } => quantity_text(*unit, *value),
            Reading::Brightness { value, over_ps } => {
                format!("{} over {}", current(*value), t(*over_ps))
            }
            Reading::Color(colors) => colors.text(),
            Reading::Screen(screen) => screen.text(&Show::default()),
            Reading::Text(lcd) => lcd.text(),
            Reading::Backlight(on) => if *on { "lit" } else { "off" }.to_string(),
            Reading::Shown(text) => text.clone(),
            Reading::Card(card) => card.text(),
            Reading::Wifi {
                connected: false, ..
            } => "disconnected".to_string(),
            Reading::Wifi { ap, ip, rssi, .. } => {
                let mut words = vec!["connected".to_string()];
                words.extend(ap.clone());
                words.extend(ip.clone());
                words.extend(rssi.map(|dbm| format!("{dbm} dBm")));
                words.join(" ")
            }
            Reading::Address(ip) => ip.clone().unwrap_or_else(|| "none".to_string()),
            Reading::Param {
                unit,
                value,
                is_bool,
            } => {
                if *is_bool {
                    if *value != 0.0 { "true" } else { "false" }.to_string()
                } else {
                    with_unit(*value, unit)
                }
            }
            Reading::Part {
                state,
                brightness,
                color,
                contact,
                quantities,
            } => {
                let mut words: Vec<String> = match contact {
                    Some(true) => vec!["closed".to_string()],
                    Some(false) => vec!["open".to_string()],
                    None => state
                        .map(|state| state.as_str().to_string())
                        .into_iter()
                        .collect(),
                };
                words.extend(
                    quantities
                        .iter()
                        .map(|(n, u, v)| format!("{n}={}", quantity_text(*u, *v))),
                );
                if let Some((value, over_ps)) = brightness {
                    words.push(format!(
                        "brightness={} over {}",
                        current(*value),
                        t(*over_ps)
                    ));
                }
                if let Some(color) = color {
                    words.push(format!("color={}", color.text()));
                }
                words.join(" ")
            }
        }
    }
}

impl Check {
    fn json(&self) -> Value {
        let mut value = json!({ "passed": self.passed, "expected": self.expected, "actual": self.actual.as_str() });
        if !self.notes.is_empty() {
            value["notes"] = json!(self.notes);
        }
        if let Some(near) = &self.near {
            value["near"] = json!({
                "reading": near.reading,
                "value": near.threshold,
                "unit": near.unit,
                "share": near.share,
            });
        }
        value
    }

    /// `, near its threshold, within 4% of it` for a passing compare close to its threshold.
    fn near_text(&self) -> String {
        self.near.as_ref().map_or(String::new(), |near| {
            format!(
                ", near its threshold, within {}% of it",
                significant(near.share * 100.0)
            )
        })
    }
}

impl Change {
    /// When it happened, or the slice end it was found by.
    pub fn ps(&self) -> u64 {
        match self {
            Change::Edge { at_ps, .. } | Change::Network { at_ps, .. } => *at_ps,
            Change::Led { by_ps, .. }
            | Change::Diagnostic { by_ps, .. }
            | Change::Serial { by_ps, .. } => *by_ps,
        }
    }

    /// Adds `next`'s text to this one's when both are the text of one port.
    fn join(&mut self, next: &Change) -> bool {
        let (
            Change::Serial {
                by_ps,
                sent_at_ps,
                part,
                port,
                name,
                text,
            },
            Change::Serial {
                by_ps: next_by,
                sent_at_ps: next_sent,
                part: next_part,
                port: next_port,
                name: next_name,
                text: next_text,
            },
        ) = (self, next)
        else {
            return false;
        };
        if part != next_part || port != next_port {
            return false;
        }
        *by_ps = *next_by;
        *sent_at_ps = *next_sent;
        name.clone_from(next_name);
        text.push_str(next_text);
        true
    }

    fn json(&self) -> Value {
        match self {
            Change::Edge { at_ps, pin, level } => {
                json!({ "kind": "edge", "at_ms": ms(at_ps), "refs": [pin], "level": level.as_str() })
            }
            Change::Led {
                by_ps,
                part,
                state,
                brightness,
                over_ps,
            } => {
                json!({
                    "kind": "led",
                    "by_ms": ms(by_ps),
                    "refs": [part],
                    "state": state.as_str(),
                    "brightness": *brightness,
                    "over_ms": ms(over_ps),
                })
            }
            Change::Serial {
                by_ps,
                sent_at_ps,
                part,
                port,
                name: _,
                text,
            } => {
                json!({
                    "kind": "serial",
                    "by_ms": ms(by_ps),
                    "sent_at_ms": ms(sent_at_ps),
                    "refs": [part],
                    "port": port,
                    "text": text,
                })
            }
            Change::Diagnostic { by_ps, diagnostic } => {
                json!({ "kind": "diagnostic", "by_ms": ms(by_ps), "diagnostic": diagnostic.json })
            }
            Change::Network { at_ps, text } => {
                json!({ "kind": "network", "at_ms": ms(at_ps), "text": text })
            }
        }
    }

    pub(crate) fn text(&self) -> String {
        match self {
            Change::Edge { at_ps, pin, level } => {
                format!("{} {pin} {}", exact(*at_ps), level.as_str())
            }
            Change::Led {
                by_ps,
                part,
                state,
                brightness,
                over_ps,
            } => format!(
                "by {} {part} {}, brightness={} over {}",
                t(*by_ps),
                state.as_str(),
                current(*brightness),
                t(*over_ps)
            ),
            Change::Serial {
                by_ps,
                sent_at_ps,
                name,
                text,
                ..
            } => format!(
                "by {} {} {text:?} (last byte sent from {})",
                t(*by_ps),
                serial_label(name.as_deref()),
                t(*sent_at_ps)
            ),
            Change::Diagnostic { by_ps, diagnostic } => {
                format!("by {} {}", t(*by_ps), diagnostic.whole())
            }
            Change::Network { at_ps, text } => format!("{} network {text}", t(*at_ps)),
        }
    }
}

impl Data {
    fn json(&self, show: &Show) -> Option<Value> {
        Some(match self {
            Data::None => return None,
            Data::Opened {
                scene,
                parts,
                engine_parts,
                nets,
                diagnostics,
                made_up,
                not_checked,
                once_records,
            } => {
                let mut body = json!({
                    "scene": scene,
                    "parts": parts,
                    "engine_parts": engine_parts,
                    "nets": nets,
                    "diagnostics": diagnostics.iter().map(|d| &d.json).collect::<Vec<_>>(),
                });
                if !made_up.is_empty() {
                    body["made_up"] = made_up
                        .iter()
                        .map(|m| {
                            json!({
                                "quantity": m.quantity.name(),
                                "value": m.quantity.row().default,
                                "unit": m.quantity.unit(),
                                "parts": m.parts,
                            })
                        })
                        .collect();
                }
                if !not_checked.is_empty() {
                    body["not_checked"] = json!(not_checked);
                }
                if !once_records.is_empty() {
                    body["not_checked_once_records"] = json!(once_records);
                }
                body
            }
            Data::Invalid(found) => json!({
                "diagnostics": found.iter().map(|d| json!({
                    "code": d.code.as_str(), "file": d.file, "line": d.line,
                    "column": d.column, "message": d.message, "hint": d.hint,
                })).collect::<Vec<_>>(),
            }),
            Data::Closed { at_ps, saw } => {
                json!({ "closed": true, "at_ms": ms(at_ps), "saw": saw })
            }
            Data::Paced { playing, played } => {
                let mut value = played
                    .as_ref()
                    .map(|stepped| stepped.json(show))
                    .unwrap_or_else(|| json!({}));
                value["playing"] = json!(playing);
                value
            }
            Data::Viewer { url, viewers } => json!({ "url": url, "viewers": viewers }),
            Data::Rendered {
                file,
                width,
                height,
                view,
                camera,
                notes,
            } => json!({
                "wrote": file,
                "width": width,
                "height": height,
                "view": view,
                "camera": camera,
                "notes": notes,
            }),
            Data::Landed {
                target, landed_ps, ..
            } => json!({ "refs": [target], "landed_ms": ms(landed_ps) }),
            Data::Touched {
                target,
                x,
                y,
                down,
                landed_ps,
            } => json!({
                "refs": [target],
                "x": x,
                "y": y,
                "down": down,
                "landed_ms": ms(landed_ps),
            }),
            Data::Set {
                quantity,
                value,
                landed_ps,
                already,
                dropped,
            } => {
                let mut body = json!({
                    "quantity": quantity.name(),
                    "value": value,
                    "unit": quantity.unit(),
                    "landed_ms": ms(landed_ps),
                });
                if *already {
                    body["already"] = json!(true);
                }
                if *dropped > 0 {
                    body["dropped"] = json!(dropped);
                }
                body
            }
            Data::SetParam {
                target,
                value,
                unit,
                is_bool,
                landed_ps,
                already,
            } => {
                let mut body = if *is_bool {
                    json!({
                        "refs": [target],
                        "value": *value != 0.0,
                        "landed_ms": ms(landed_ps),
                    })
                } else {
                    json!({
                        "refs": [target],
                        "value": value,
                        "unit": unit,
                        "landed_ms": ms(landed_ps),
                    })
                };
                if *already {
                    body["already"] = json!(true);
                }
                body
            }
            Data::World { quantity, value } => json!({
                "quantity": quantity.name(),
                "value": value,
                "unit": quantity.unit(),
            }),
            Data::Network { path, value, .. } => json!({ "path": path, "value": value }),
            Data::SetNetwork { path, value, at_ps } => {
                json!({ "path": path, "value": value, "at_ms": ms(at_ps) })
            }
            Data::Published {
                topic,
                payload,
                retain,
                at_ps,
            } => {
                json!({ "topic": topic, "payload": payload, "retain": retain, "at_ms": ms(at_ps) })
            }
            Data::Got(got) => {
                let mut body = json!({
                    "refs": [got.target],
                    "kind": got.value.kind(),
                    "value": got.value.json(show),
                });
                if !got.notes.is_empty() {
                    body["notes"] = json!(got.notes);
                }
                body
            }
            Data::File { target, file } => {
                json!({
                    "refs": [target],
                    "file": file.path,
                    "bytes": file.size,
                    "text": file.bytes().and_then(|bytes| String::from_utf8(bytes).ok()),
                })
            }
            Data::Taken {
                target,
                files,
                bytes,
                wrote,
            } => json!({ "refs": [target], "files": files, "bytes": bytes, "wrote": wrote }),
            Data::Serial(ports) => {
                json!({ "ports": ports.iter().map(PortSerial::json).collect::<Vec<_>>() })
            }
            Data::Stepped(stepped) => stepped.json(show),
            Data::Snapshot(snapshot) => json!({
                "scene": snapshot.scene,
                "parts": snapshot.parts.iter().map(|p| json!({
                    "refs": [p.name],
                    "type": p.ty,
                    // A screen gives its summary, as the text does, and `get` its rows.
                    "value": p.value.as_ref().map(|r| match r {
                        Reading::Screen(screen) => screen.json_rows(false),
                        other => other.json(&Show::default()),
                    }),
                    "pins": p.pins.iter().map(|(pin, r)| (pin.clone(), r.json(&Show::default()))).collect::<serde_json::Map<_, _>>(),
                })).collect::<Vec<_>>(),
                "serial": snapshot.serial.iter().map(PortSerial::json).collect::<Vec<_>>(),
                "diagnostics": snapshot.diagnostics.iter().map(|d| &d.json).collect::<Vec<_>>(),
                "notes": snapshot.notes,
            }),
            Data::Checked(check) => check.json(),
        })
    }

    fn text(&self, t_ps: u64, show: &Show) -> Text {
        let mut out = Text::default();
        match self {
            Data::None | Data::Invalid(_) => {}
            Data::Opened {
                scene,
                parts,
                engine_parts,
                nets,
                diagnostics,
                made_up,
                not_checked,
                once_records,
            } => {
                let _ = write!(
                    out,
                    "opened {scene} at t=0: {} ({}, {nets} nets)",
                    parts.join(", "),
                    orbe_scene::part_counts(parts.len(), *engine_parts)
                );
                if !made_up.is_empty() {
                    let _ = write!(out, "\n  {}", made_up_note(made_up));
                }
                if let Some(line) = open_not_checked_line(not_checked.len(), once_records.len()) {
                    let _ = write!(out, "\n  {line}");
                }
                for line in grouped(&diagnostics.iter().collect::<Vec<_>>())
                    .into_iter()
                    .flatten()
                {
                    out.push_str("\n  ");
                    out.push(&line);
                }
            }
            Data::Closed { at_ps, saw } => {
                let _ = write!(out, "closed at t={}; this session saw {saw}", t(*at_ps));
            }
            Data::Paced {
                played: Some(stepped),
                ..
            } => stepped.write_text(&mut out, t_ps, show),
            Data::Paced {
                playing: true,
                played: None,
            } => {
                let _ = write!(out, "playing from t={}", t(t_ps));
            }
            Data::Paced {
                playing: false,
                played: None,
            } => {
                let _ = write!(out, "paused at t={}", t(t_ps));
            }
            Data::Viewer { url, .. } => out.push_str(url),
            Data::Rendered {
                file,
                width,
                height,
                view,
                notes,
                ..
            } => {
                let _ = write!(out, "wrote {file}, {width}x{height}, {view} view");
                for note in notes {
                    let _ = write!(out, "\nnote: {note}");
                }
            }
            Data::Landed {
                target,
                pressed,
                landed_ps,
            } => {
                let verb = if *pressed { "pressed" } else { "released" };
                let at = exact(*landed_ps);
                let _ = write!(out, "{verb} {target} at t={at}; reads show it after t={at}");
            }
            Data::Touched {
                target,
                x,
                y,
                down,
                landed_ps,
            } => {
                let verb = if *down {
                    "touched"
                } else {
                    "lifted the finger off"
                };
                let at = exact(*landed_ps);
                let _ = write!(out, "{verb} {target} at ({x}, {y}) at t={at}");
            }
            Data::Set {
                quantity,
                value,
                landed_ps,
                already,
                dropped,
            } => {
                if *already {
                    let _ = write!(
                        out,
                        "{} is already {value} {}",
                        quantity.name(),
                        quantity.unit()
                    );
                    if *dropped > 0 {
                        let steps = if *dropped == 1 { "step" } else { "steps" };
                        let _ = write!(
                            out,
                            "; dropped {dropped} later scheduled {steps} of {}",
                            quantity.name()
                        );
                    }
                } else {
                    let at = exact(*landed_ps);
                    let _ = write!(
                        out,
                        "set {} to {value} {} at t={at}",
                        quantity.name(),
                        quantity.unit()
                    );
                    if *dropped > 0 {
                        let steps = if *dropped == 1 { "step" } else { "steps" };
                        let _ = write!(
                            out,
                            "; dropped {dropped} later scheduled {steps} of {}",
                            quantity.name()
                        );
                    } else {
                        let _ = write!(out, "; reads show it after t={at}");
                    }
                }
            }
            Data::SetParam {
                target,
                value,
                unit,
                is_bool,
                landed_ps,
                already,
            } => {
                let shown = if *is_bool {
                    if *value != 0.0 { "true" } else { "false" }.to_string()
                } else {
                    with_unit(*value, unit)
                };
                if *already {
                    let _ = write!(out, "{target} is already {shown}");
                } else {
                    let at = exact(*landed_ps);
                    let _ = write!(
                        out,
                        "set {target} to {shown} at t={at}; reads show it after t={at}"
                    );
                }
            }
            Data::World { quantity, value } => {
                let _ = write!(out, "{} {value} {}", quantity.name(), quantity.unit());
            }
            Data::Network { text, .. } => out.push_str(text),
            Data::SetNetwork { path, value, at_ps } => {
                let _ = write!(out, "set {path} to {value} at t={}", exact(*at_ps));
            }
            Data::Published {
                topic,
                payload,
                retain,
                at_ps,
            } => {
                let retained = if *retain { " retained" } else { "" };
                let _ = write!(
                    out,
                    "published {payload:?}{retained} on {topic} at t={}",
                    exact(*at_ps)
                );
            }
            Data::File { file, .. } => {
                match file.bytes().map(String::from_utf8) {
                    Some(Ok(text)) => out.push_str(&text.replace("\r\n", "\n")),
                    bytes => {
                        let why = bytes.map_or("too long to print", |_| "not text");
                        let _ = write!(out, "{}, {why}; --out <file> writes it", file.text());
                    }
                };
            }
            Data::Taken {
                target,
                files,
                bytes,
                wrote,
            } => {
                let s = if *files == 1 { "" } else { "s" };
                let _ = write!(
                    out,
                    "{target}: {files} file{s}, {bytes} bytes\nwrote {wrote}"
                );
            }
            Data::Serial(ports) => {
                for port in ports {
                    if ports.len() > 1 {
                        if !out.as_str().is_empty() && !out.as_str().ends_with('\n') {
                            out.push_str("\n");
                        }
                        let _ = writeln!(out, "{}:", port.label());
                    }
                    // A sketch's println ends each line with a carriage return and a newline.
                    out.push_str(&port.text.replace("\r\n", "\n"));
                    if let Some(held) = held(port.held) {
                        if !port.text.is_empty() && !port.text.ends_with('\n') {
                            out.push_str("\n");
                        }
                        let _ = write!(out, "({held})");
                    }
                }
            }
            Data::Got(got) => {
                match &got.value {
                    Reading::Screen(screen) => {
                        let _ = write!(out, "{} {}", got.target, screen.text(show));
                    }
                    value => {
                        let _ = write!(out, "{} {}", got.target, value.text());
                    }
                }
                for note in &got.notes {
                    let _ = write!(out, "\n  note: {note}");
                }
            }
            Data::Stepped(stepped) => stepped.write_text(&mut out, t_ps, show),
            Data::Snapshot(snapshot) => {
                let _ = write!(out, "t={}  scene={}", t(t_ps), snapshot.scene);
                let width = snapshot
                    .parts
                    .iter()
                    .map(|p| p.name.len())
                    .max()
                    .unwrap_or(0);
                let ty_width = snapshot.parts.iter().map(|p| p.ty.len()).max().unwrap_or(0);
                for part in &snapshot.parts {
                    let mut words: Vec<String> = part.value.iter().map(Reading::brief).collect();
                    words.extend(
                        part.pins
                            .iter()
                            .map(|(pin, r)| format!("{pin}={}", r.brief())),
                    );
                    let line = format!(
                        "{:width$}  {:ty_width$}  {}",
                        part.name,
                        part.ty,
                        words.join("  ")
                    );
                    let _ = write!(out, "\n{}", line.trim_end());
                }
                for port in &snapshot.serial {
                    let _ = write!(out, "\n{}  {:?}", port.label(), port.text);
                    if let Some(held) = held(port.held) {
                        let _ = write!(out, " ({held})");
                    }
                }
                for note in &snapshot.notes {
                    let _ = write!(out, "\nnote: {note}");
                }
                if snapshot.diagnostics.is_empty() {
                    out.push_str("\ndiagnostics  none");
                }
                let diagnostics: Vec<&Diagnostic> = snapshot.diagnostics.iter().collect();
                for line in grouped(&diagnostics).into_iter().flatten() {
                    out.push_str("\n");
                    out.push(&line);
                }
            }
            Data::Checked(check) => {
                let _ = write!(out, "passed {} (", check.expected);
                out.push(&check.actual);
                let _ = write!(out, "){}", check.near_text());
            }
        }
        out
    }

    fn check(&self) -> Option<&Check> {
        match self {
            Data::Checked(check) => Some(check),
            Data::Stepped(stepped) => stepped.check.as_ref(),
            _ => None,
        }
    }
}

impl Reply {
    pub fn ok(&self) -> bool {
        self.error.is_none()
    }

    /// The warnings this reply reports as new: an `open`'s, and each one a step raised.
    pub fn warnings(&self) -> Vec<&Diagnostic> {
        fn stepped(stepped: &Stepped) -> Vec<&Diagnostic> {
            stepped
                .changes
                .iter()
                .filter_map(|c| match c {
                    Change::Diagnostic { diagnostic, .. } => Some(diagnostic),
                    _ => None,
                })
                .collect()
        }
        match &self.data {
            Data::Opened { diagnostics, .. } => diagnostics.iter().collect(),
            Data::Stepped(s) => stepped(s),
            Data::Paced {
                played: Some(s), ..
            } => stepped(s),
            _ => Vec::new(),
        }
    }

    /// Exit codes: 0 when it succeeded, [`crate::EXIT_USAGE`] for a usage error,
    /// [`crate::EXIT_IO`] for an io error, [`crate::EXIT_LOST`] when the session's process
    /// is gone, and [`crate::EXIT_FAILED`] for any other refusal.
    pub fn exit(&self) -> u8 {
        match self.error.as_ref().map(|e| &e.code) {
            None => 0,
            Some(Code::Usage) => crate::EXIT_USAGE,
            Some(Code::IoError) => crate::EXIT_IO,
            Some(Code::SessionCrashed) => crate::EXIT_LOST,
            Some(_) => crate::EXIT_FAILED,
        }
    }

    /// The `expected` and `actual` of a failed `expect` or `step --until`.
    pub fn check(&self) -> Option<&Check> {
        self.data.check()
    }

    pub fn json(&self) -> Value {
        self.json_with(&Show::default())
    }

    /// The envelope, with what a flag asks for beyond the default.
    pub fn json_with(&self, show: &Show) -> Value {
        let mut value = serde_json::to_value(self.envelope(show)).expect("an envelope serializes");
        if let Some(note) = &self.previous_crash {
            let data = value
                .as_object_mut()
                .expect("an envelope is an object")
                .entry("data")
                .or_insert_with(|| json!({}));
            data.as_object_mut()
                .expect("data is an object")
                .insert("previous_crash".to_string(), note.clone().into());
        }
        value
    }

    pub(crate) fn envelope(&self, show: &Show) -> Envelope<'_> {
        let outcome = match &self.error {
            None => Outcome::Done { ok: Bool },
            Some(error) => Outcome::Refused {
                ok: Bool,
                error: ReplyError {
                    code: error.code.as_str(),
                    message: &error.message,
                    hint: &error.hint,
                },
            },
        };
        Envelope {
            session: &self.session,
            t_ms: crate::duration::ms_value(self.t_ps),
            state: self.state,
            data: self.data.json(show),
            outcome,
        }
    }

    /// [`Reply::text_with`] by default, as a `String`, which does not say where its warnings are.
    /// For a test. A command prints [`Reply::text_with`].
    pub fn text(&self) -> String {
        self.text_with(&Show::default()).as_str().to_string()
    }

    /// The text, with what a flag asks for beyond the default.
    pub fn text_with(&self, show: &Show) -> Text {
        let Some(error) = &self.error else {
            return self.with_crash(self.data.text(self.t_ps, show));
        };
        let mut out = Text::default();
        match &self.data {
            Data::Invalid(found) => {
                for d in hinted_once(found.iter().map(Finding::text).collect()) {
                    out.push(&d);
                    out.push_str("\n");
                }
                // One finding whose code, message and hint are this error is already
                // printed above. A second line would repeat it.
                if let [one] = found.as_slice()
                    && one.code == error.code.as_str()
                    && one.message == error.message
                    && one.hint == error.hint
                {
                    out.truncate(out.as_str().len() - 1);
                    return self.with_crash(out);
                }
            }
            Data::Stepped(_) => {
                out.push(&self.data.text(self.t_ps, show));
                out.push_str("\n");
            }
            _ => {}
        }
        let mut said = format!("error[{}]: {}", error.code.as_str(), error.message);
        if error.code == Code::ExpectFailed {
            let _ = write!(said, " at t={}", t(self.t_ps));
        }
        let brief = said.clone();
        let mut rest = String::new();
        if let Some(check) = self.check() {
            let _ = write!(said, "\n  expected: {}\n  actual:   ", check.expected);
            // The warnings a check read are findings of their own.
            if check.actual.found().is_empty() {
                said.push_str(check.actual.as_str());
            } else {
                out.push(&Text::finding(
                    Rank::Error,
                    &brief,
                    std::mem::take(&mut said),
                ));
                out.push(&check.actual);
            }
            for note in &check.notes {
                let _ = write!(rest, "\n  note: {note}");
            }
        }
        if !error.hint.is_empty() {
            let _ = write!(rest, "\n  hint: {}", error.hint);
        }
        if said.is_empty() {
            out.push_str(&rest);
        } else {
            out.push(&Text::finding(Rank::Error, brief, said + &rest));
        }
        self.with_crash(out)
    }

    /// `text`, then the crash of the session before, when there was one.
    fn with_crash(&self, mut text: Text) -> Text {
        if let Some(note) = &self.previous_crash {
            if !text.as_str().is_empty() {
                text.push_str("\n");
            }
            text.push(&Text::finding(Rank::Problem, note, note));
        }
        text
    }
}

/// The one line a run gives for what it simplifies, such as "3 things not checked in this
/// scene", with the command that lists them, or `None` when it simplifies nothing.
pub fn not_checked_line(count: usize) -> Option<String> {
    open_not_checked_line(count, 0)
}

/// The line `open` gives for what a run simplifies: `count` things whatever the run does, and
/// `once_records` more once a bus runs as records, which no run has done at open. `None` when
/// both are 0.
fn open_not_checked_line(count: usize, once_records: usize) -> Option<String> {
    let things = |n: usize| match n {
        1 => "1 thing".to_string(),
        n => format!("{n} things"),
    };
    let what = match (count, once_records) {
        (0, 0) => return None,
        (n, 0) => format!("{} not checked in this scene", things(n)),
        (0, m) => format!(
            "{} not checked in this scene once the sketch sends data over a bus",
            things(m)
        ),
        (n, m) => format!(
            "{} not checked in this scene, and {m} more once the sketch sends data over a bus",
            things(n)
        ),
    };
    let them = if count + once_records == 1 {
        "it"
    } else {
        "them"
    };
    Some(format!("{what}; `orbe sheet --only bench` lists {them}"))
}

/// The line `open` prints for the world quantities parts read that the scene leaves unset,
/// such as `note: the scene sets no temperature, so s1 reads the default 25 degC; set it in
/// the scene's "world", as in "world": { "temperature": 25 }`.
fn made_up_note(made_up: &[orbe_scene::MadeUp]) -> String {
    let list = |items: Vec<String>, last_word: &str| match items.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} {last_word} {last}", rest.join(", ")),
    };
    let and = |items: Vec<String>| list(items, "and");
    let mut readers: Vec<&str> = Vec::new();
    for name in made_up.iter().flat_map(|m| &m.parts) {
        if !readers.contains(&name.as_str()) {
            readers.push(name);
        }
    }
    let one = made_up.len() == 1;
    let names = list(
        made_up
            .iter()
            .map(|m| m.quantity.name().to_string())
            .collect(),
        "or",
    );
    let values = and(made_up
        .iter()
        .map(|m| format!("{} {}", m.quantity.row().default, m.quantity.unit()))
        .collect());
    let world = made_up
        .iter()
        .map(|m| format!("\"{}\": {}", m.quantity.name(), m.quantity.row().default))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "note: the scene sets no {names}, so {} {} the {} {values}; set {} in the scene's \"world\", as in \"world\": {{ {world} }}",
        and(readers.iter().map(|r| r.to_string()).collect()),
        if readers.len() == 1 { "reads" } else { "read" },
        if one { "default" } else { "defaults" },
        if one { "it" } else { "them" },
    )
}

#[cfg(test)]
mod tests {
    use orbe_scene::Text;

    use super::{
        ChipShare, ChipTime, current, current_beside, current_beside_all, number, number_beside,
    };
    use crate::condition::{Amount, Unit};

    #[test]
    fn a_current_prints_to_three_significant_digits_and_zero_under_a_nanoamp() {
        for (amperes, shown) in [
            (0.0, "0 A"),
            (1.8, "1.8 A"),
            (0.5, "500 mA"),
            (0.04, "40 mA"),
            (0.011292504388060703, "11.3 mA"),
            (0.004627811350286439, "4.63 mA"),
            (0.06978612345678901, "69.8 mA"),
            (-0.00047583015647667537, "-476 µA"),
            (2.5e-8, "25 nA"),
            (1.2775403302175985e-13, "0 A"),
            (-3e-10, "0 A"),
        ] {
            assert_eq!(current(amperes), shown, "{amperes}");
            let parsed = Amount::parse(&shown.replace(' ', "")).unwrap();
            assert_eq!(parsed.unit, Unit::Ampere, "{shown}");
        }
    }

    /// A reading prints enough digits to tell it from the threshold it missed.
    #[test]
    fn a_reading_never_prints_as_the_threshold_it_differs_from() {
        assert_eq!(number(4.4996), "4.5");
        assert_eq!(number_beside(4.4996, 4.5), "4.4996");
        assert_eq!(number_beside(4.5, 4.5), "4.5");
        assert_eq!(number_beside(4.6234, 4.5), "4.62");
        assert_eq!(current_beside(0.0050001, 0.005), "5.0001 mA");
        assert_eq!(current_beside(5e-10, 0.0), "0.5 nA");
        assert_eq!(current_beside(5e-10, 0.002), "0 A");
        assert_eq!(current_beside(0.0, 0.0), "0 A");
        assert_eq!(current_beside(9.999e-10, 1e-9), "0.9999 nA");
        assert_eq!(current_beside(-9.999e-10, -1e-9), "-0.9999 nA");
        assert_eq!(current_beside(9.9996e-10, 1.00004e-9), "0.99996 nA");
        assert_eq!(current_beside_all(0.0019999, &[0.002, 1e-5]), "1.9999 mA");
    }

    /// A board's accepted warning and the same warning on a part the maker wired print apart,
    /// so the maker's never reads as accepted.
    #[test]
    fn an_accepted_warning_never_groups_with_one_nothing_accepted() {
        use super::{Diagnostic, grouped};
        let warning = |name: &str, accepted: bool| {
            let mut json = serde_json::json!({
                "severity": "warning",
                "message": format!("{name} supply drops to 3.3 V, below its 3.7 V minimum"),
                "refs": [name],
            });
            if accepted {
                json["accepted"] =
                    serde_json::json!({ "by": "part", "name": "board.led.VDD", "why": "x" });
            }
            Diagnostic {
                code: "rating.supply_low".into(),
                json,
                source: String::new(),
            }
        };
        let board = warning("board.3V3", true);
        let stick = warning("stick.5V", false);
        let shown = grouped(&[&board, &stick]);
        let shown: Vec<&str> = shown.iter().flatten().map(Text::as_str).collect();
        assert_eq!(
            shown,
            [
                "accepted warning[rating.supply_low] board.3V3 supply drops to 3.3 V, below its 3.7 V minimum",
                "warning[rating.supply_low] stick.5V supply drops to 3.3 V, below its 3.7 V minimum",
            ]
        );
    }

    /// One line for several pins prints each one's own time, and a pin that warned for two
    /// times has a line for each.
    #[test]
    fn each_copy_a_line_names_has_its_own_time() {
        use super::{Diagnostic, grouped};
        let gate = |name: &str, message: &str| Diagnostic {
            code: "chip.undriven".into(),
            json: serde_json::json!({
                "severity": "warning",
                "message": format!("nothing drives {name} {message}"),
                "refs": [name],
            }),
            source: String::new(),
        };
        let shown = |all: &[Diagnostic]| -> Vec<String> {
            let shown = grouped(&all.iter().collect::<Vec<_>>());
            assert_eq!(shown.len(), all.len());
            (shown.iter().flatten().map(|line| line.as_str().to_string())).collect()
        };
        assert_eq!(
            shown(&[
                gate("q1.gate", "for 10ms"),
                gate("q2.gate", "for 50ms"),
                gate("q3.gate", "for 10ms"),
                gate("q1.gate", "for 50ms"),
                gate("q1.gate", "for 10ms"),
            ]),
            [
                "warning[chip.undriven] nothing drives q1.gate, and likewise q2.gate (50ms) and q3.gate, for 10ms",
                "warning[chip.undriven] nothing drives q1.gate for 50ms",
            ]
        );
        // With two times in a message, a time beside a pin would not say which one it is.
        assert_eq!(
            shown(&[
                gate("q1.gate", "for 10ms from 1ms"),
                gate("q2.gate", "for 50ms from 1ms"),
                gate("q3.gate", "for 50ms from 1ms"),
            ]),
            [
                "warning[chip.undriven] nothing drives q1.gate for 10ms from 1ms",
                "warning[chip.undriven] nothing drives q2.gate, and likewise q3.gate, for 50ms from 1ms",
            ]
        );
    }

    #[test]
    fn the_made_up_note_names_each_quantity_its_readers_and_how_to_set_it() {
        use orbe_engine::world::Quantity;
        use orbe_scene::MadeUp;
        let made_up = |quantity, parts: &[&str]| MadeUp {
            quantity,
            parts: parts.iter().map(|p| p.to_string()).collect(),
        };
        assert_eq!(
            super::made_up_note(&[made_up(Quantity::Light, &["ldr"])]),
            "note: the scene sets no light, so ldr reads the default 300 lx; set it in the scene's \"world\", as in \"world\": { \"light\": 300 }"
        );
        assert_eq!(
            super::made_up_note(&[
                made_up(Quantity::Temperature, &["s1", "s2"]),
                made_up(Quantity::Humidity, &["s2"]),
                made_up(Quantity::Pressure, &["baro"]),
            ]),
            "note: the scene sets no temperature, humidity or pressure, so s1, s2 and baro read the defaults 25 degC, 50 %RH and 101325 Pa; set them in the scene's \"world\", as in \"world\": { \"temperature\": 25, \"humidity\": 50, \"pressure\": 101325 }"
        );
    }

    #[test]
    fn a_chip_time_line_names_only_parts_that_say_more() {
        let share = |name: &str, share, within: &[(&str, f64)]| ChipShare {
            name: name.into(),
            share,
            within: within.iter().map(|&(name, n)| (name.into(), n)).collect(),
        };
        let time = ChipTime {
            cpu: "nano".into(),
            unnamed: None,
            shares: vec![
                share("draw", 0.7, &[("sqrt", 0.5), ("itself", 0.2)]),
                share("count", 0.28, &[("itself", 0.28)]),
                share("read", 0.012, &[("a", 0.006), ("b", 0.006)]),
                share("rare", 0.008, &[]),
            ],
        };
        let mut out = Text::default();
        time.write_text(&mut out);
        let lines: Vec<&str> = out.as_str().lines().skip(2).map(str::trim).collect();
        assert_eq!(
            lines,
            ["70%  draw (sqrt 50%, itself 20%)", "28%  count", "1%  read"]
        );
    }
}
