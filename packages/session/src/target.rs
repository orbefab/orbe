//! Refs as written, `@btn1` or `@nano.D13`, and what they name in the reader's map.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use orbe_engine::blob::Blobs;
use orbe_engine::name::Quantity;
use orbe_scene::{MapParam, MapPart, RefMap};
use serde::{Deserialize, Serialize};

use crate::reply::{Code, Error};

/// `@` and a dotted scene name, such as `@nano.D13` or `@led1.i`: a part and the names below
/// it, none empty. Its wire form is that text, read by `parse`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Ref {
    part: String,
    below: Vec<String>,
}

impl Ref {
    pub fn parse(text: &str) -> Result<Ref, String> {
        let name = text.strip_prefix('@').ok_or_else(|| {
            format!("`{text}` is not a ref; a ref is `@` and a name, such as `@btn1`")
        })?;
        let mut segs = name.split('.').map(str::to_string);
        let part = segs.next().unwrap_or_default();
        let below: Vec<String> = segs.collect();
        if part.is_empty() || below.iter().any(String::is_empty) {
            return Err(format!("`{text}` has an empty name between dots"));
        }
        Ok(Ref { part, below })
    }
}

impl TryFrom<String> for Ref {
    type Error = String;

    fn try_from(text: String) -> Result<Ref, String> {
        Ref::parse(&text)
    }
}

impl From<Ref> for String {
    fn from(r: Ref) -> String {
        r.to_string()
    }
}

#[cfg(test)]
impl schemars::JsonSchema for Ref {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Ref".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "`@` and a dotted scene name, such as `@btn1` or `@nano.D13`.",
            "type": "string",
            "pattern": "^@",
        })
    }
}

impl fmt::Display for Ref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "@{}", self.part)?;
        self.below.iter().try_for_each(|seg| write!(f, ".{seg}"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A part, by its dotted path.
    Part(String),
    /// A pin, with the engine net it sits on. `None` when the pin is not simulated.
    Pin {
        path: String,
        pin: String,
        net: Option<String>,
    },
    /// A quantity of the part's one engine part.
    Quantity {
        path: String,
        engine: String,
        quantity: Quantity,
    },
    /// The average forward current of a part that states `lit` and `dim`.
    Brightness { path: String },
    /// The average lit-dot current of a MAX7219 matrix part (single or chained).
    MatrixBrightness { path: String },
    /// The colours an addressable LED part last latched, by its reading `"of": "rgb"`.
    Color {
        path: String,
        reading: String,
        engine: String,
    },
    /// A servo's shaft angle, in degrees.
    Angle {
        path: String,
        reading: String,
        engine: String,
    },
    /// What a screen part shows, by its reading `"of": "screen"`.
    Screen {
        path: String,
        reading: String,
        engine: String,
    },
    /// The visible text lines of a character LCD, by its reading `"of": "text"`.
    Text {
        path: String,
        reading: String,
        engine: String,
    },
    /// The backlight state of a character LCD, by its reading `"of": "backlight"`.
    Backlight {
        path: String,
        reading: String,
        engine: String,
    },
    /// A param the part file declares, live or fixed for the run.
    Param {
        path: String,
        param: String,
        spec: MapParam,
    },
    /// The frequency a part's `"of": "hz"` reading reports, in hertz.
    Hertz { path: String },
    /// The digit a 7-segment part shows, from its `digit` reading.
    Digit { path: String },
}

/// The part states a `digit` reading of its lit segments.
pub(crate) fn digit_reading(part: &MapPart) -> bool {
    part.readings
        .get("digit")
        .is_some_and(|reading| reading.of == "segments")
}

/// The name of the part's reading `"of": "angle"`, its shaft angle in degrees.
pub(crate) fn angle_reading(part: &MapPart) -> Option<&str> {
    part.readings
        .iter()
        .find(|(_, reading)| reading.of == "angle")
        .map(|(name, _)| name.as_str())
}

/// The name of the part's reading `"of": "rgb"`, the colours its LED chain latched.
pub(crate) fn rgb_reading(part: &MapPart) -> Option<&str> {
    part.readings
        .iter()
        .find(|(_, reading)| reading.of == "rgb")
        .map(|(name, _)| name.as_str())
}

/// The name of the part's reading `"of": "hz"`, the frequency across it.
pub(crate) fn hz_reading(part: &MapPart) -> Option<&str> {
    part.readings
        .iter()
        .find(|(_, reading)| reading.of == "hz")
        .map(|(name, _)| name.as_str())
}

/// The name of the part's reading `"of": "screen"`, what its glass shows.
pub(crate) fn screen_reading(part: &MapPart) -> Option<&str> {
    part.readings
        .iter()
        .find(|(_, reading)| reading.of == "screen")
        .map(|(name, _)| name.as_str())
}

/// The name of the part's reading `"of": "text"`, the visible text on its character LCD.
pub(crate) fn text_reading(part: &MapPart) -> Option<&str> {
    part.readings
        .iter()
        .find(|(_, reading)| reading.of == "text")
        .map(|(name, _)| name.as_str())
}

/// The one character-LCD engine part (`hd44780` or `hd44780_i2c`) at `path` or among its
/// descendants.
pub(crate) fn lcd_engine(map: &RefMap, path: &str) -> Result<String, Error> {
    let mut found = Vec::new();
    collect_kind(map, path, "hd44780", &mut found);
    collect_kind(map, path, "hd44780_i2c", &mut found);
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(Error::new(
            Code::NoReading,
            format!("`{path}` has no character LCD engine part"),
            "read text or backlight from a character LCD part or module".to_string(),
        )),
        many => Err(Error::new(
            Code::NoReading,
            format!("`{path}` holds {} character LCD parts", many.len()),
            "name one character LCD part".to_string(),
        )),
    }
}

/// Every screen engine part at `path` or among its descendants, as `(descendant_path, engine_name)`.
pub(crate) fn screen_engines(map: &RefMap, path: &str) -> Vec<(String, String)> {
    fn collect(map: &RefMap, path: &str, out: &mut Vec<(String, String)>) {
        let Some(part) = map.parts.get(path) else {
            return;
        };
        if screen_reading(part).is_some()
            && let [one] = part.engine.as_slice()
        {
            out.push((path.to_string(), one.name.clone()));
        }
        for child in &part.children {
            collect(map, &format!("{path}.{child}"), out);
        }
    }
    let mut found = Vec::new();
    collect(map, path, &mut found);
    found
}

/// Whether `path` or its descendants include at least one `max7219` engine part.
pub(crate) fn has_max7219(map: &RefMap, path: &str) -> bool {
    let mut found = Vec::new();
    collect_kind(map, path, "max7219", &mut found);
    !found.is_empty()
}

fn collect_kind(map: &RefMap, path: &str, kind: &str, out: &mut Vec<String>) {
    let Some(part) = map.parts.get(path) else {
        return;
    };
    for engine in &part.engine {
        if engine.kind == kind {
            out.push(engine.name.clone());
        }
    }
    for child in &part.children {
        collect_kind(map, &format!("{path}.{child}"), kind, out);
    }
}

pub(crate) const QUANTITIES: [Quantity; 8] = [
    Quantity::I,
    Quantity::V,
    Quantity::P,
    Quantity::Ib,
    Quantity::Ic,
    Quantity::Id,
    Quantity::Iin,
    Quantity::Iout,
];

/// Where a [`ROWS`] entry matches. A new reading is one more row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// The segment is the last one.
    Last,
    /// The segment may have names under it. Checked before a child of the same name.
    /// A row that finds such a child returns nothing, so the child wins. A radio's `wifi`,
    /// then `ip`, is one `Ahead` row.
    Ahead,
}

/// One kind of reading [`ROWS`] names. `resolve` and [`reads`] both walk this list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `brightness` when the part states `lit`.
    Brightness,
    /// `brightness` when a MAX7219 sits here or below, and the part states no `lit`.
    MatrixBrightness,
    /// `digit` when the part states a digit of its segments.
    Digit,
    /// The name of the reading whose `of` is this.
    Of(&'static str),
    /// A quantity the part's one engine reports.
    Quantity,
    /// A param `set` changes while a session runs.
    Param,
}

struct Row {
    place: Place,
    kind: Kind,
}

/// The readings a ref can name, in the order `resolve` tries them.
const ROWS: &[Row] = &[
    Row {
        place: Place::Last,
        kind: Kind::Brightness,
    },
    Row {
        place: Place::Last,
        kind: Kind::MatrixBrightness,
    },
    Row {
        place: Place::Last,
        kind: Kind::Digit,
    },
    Row {
        place: Place::Last,
        kind: Kind::Of("rgb"),
    },
    Row {
        place: Place::Last,
        kind: Kind::Of("hz"),
    },
    Row {
        place: Place::Last,
        kind: Kind::Of("angle"),
    },
    Row {
        place: Place::Last,
        kind: Kind::Of("screen"),
    },
    Row {
        place: Place::Last,
        kind: Kind::Of("text"),
    },
    Row {
        place: Place::Last,
        kind: Kind::Of("backlight"),
    },
    Row {
        place: Place::Last,
        kind: Kind::Quantity,
    },
    Row {
        place: Place::Last,
        kind: Kind::Param,
    },
];

/// What `orbe get @<id>` can read on one part: state words for the part itself, the segments
/// under it, and one hole when the part is a board of holes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reads {
    /// Words for `orbe get @<id>` itself, such as `lit, dim or off`. Absent when that ref is
    /// not how the part is read.
    pub state: Option<String>,
    /// Segments that resolve under the part. Hole pins are left out.
    pub segments: Vec<String>,
    /// One hole pin. The other holes read the same way. Absent when the part has no holes.
    pub hole: Option<String>,
}

/// The segments [`ROWS`] offers on `path`, then its pins, holes aside.
pub fn reads(map: &RefMap, path: &str, reports: &dyn Fn(&str) -> Vec<Quantity>) -> Reads {
    let part = &map.parts[path];
    let mut segments = Vec::new();
    for row in ROWS.iter().filter(|row| row.place == Place::Last) {
        for name in offer(row.kind, Some(map), path, part, reports) {
            // `resolve` accepts every declared param, so `get` can say a fixed one is fixed
            // for the run. The card names only the params `set` changes. It names `brightness`
            // only for the one lamp `get` averages; a part of several LEDs reads each one.
            if row.kind == Kind::Param && !part.params.get(&name).is_some_and(|spec| spec.live) {
                continue;
            }
            if row.kind == Kind::Brightness && !lamp(path, part, reports) {
                continue;
            }
            segments.push(name);
        }
    }
    let holes: BTreeSet<&str> = part.holes.iter().map(String::as_str).collect();
    for pin in part.pins.keys() {
        if !holes.contains(pin.as_str()) {
            segments.push(pin.clone());
        }
    }
    let state = if lamp(path, part, reports) {
        Some("lit, dim or off".to_string())
    } else if part
        .readings
        .values()
        .any(|reading| reading.of == "contact")
    {
        Some("closed or open".to_string())
    } else {
        None
    };
    Reads {
        state,
        segments,
        hole: part.holes.first().cloned(),
    }
}

/// One short line of the refs [`reads`] named, as `@<id>` and `@<id>.<segment>`. Empty when
/// the part has nothing to read.
pub fn read_line(id: &str, reads: &Reads) -> String {
    let mut refs = Vec::new();
    if let Some(state) = &reads.state {
        refs.push(format!("`@{id}` ({state})"));
    }
    for seg in &reads.segments {
        refs.push(format!("`@{id}.{seg}`"));
    }
    let holes = reads
        .hole
        .as_ref()
        .map(|pin| format!("`@{id}.{pin}` and its other holes"));
    match (refs.is_empty(), holes) {
        (true, None) => String::new(),
        (true, Some(holes)) => format!("read with `orbe get` {holes}"),
        (false, None) => format!("read with `orbe get` {}", refs.join(", ")),
        (false, Some(holes)) => format!("read with `orbe get` {}, {holes}", refs.join(", ")),
    }
}

/// Quantities each engine part reports, from the model, keyed by the engine part's name.
/// This is the set a probe lists for that model.
pub fn model_reports(json: &str, blobs: &Blobs) -> BTreeMap<String, Vec<Quantity>> {
    let Ok(net) = orbe_engine::netlist::parse_with(json.as_bytes(), blobs) else {
        return BTreeMap::new();
    };
    net.parts()
        .map(|(_, part)| {
            (
                part.name.as_str().to_string(),
                part.model.quantities().to_vec(),
            )
        })
        .collect()
}

/// Walks one instance per segment from the scene. The last segment may also be a pin, a
/// reading from [`ROWS`], or a param. `reports` lists the quantities the engine reports for
/// an engine part.
pub fn resolve(
    map: &RefMap,
    r: &Ref,
    reports: &dyn Fn(&str) -> Vec<Quantity>,
) -> Result<Target, Error> {
    let first = &r.part;
    if !map.top.contains(first) {
        return Err(unknown(
            r,
            format!("no part named `{first}`"),
            format!("parts: {}", map.top.join(", ")),
        ));
    }
    let mut path = first.clone();
    for (i, seg) in r.below.iter().enumerate() {
        let part = &map.parts[&path];
        let last = i + 1 == r.below.len();
        let rest = &r.below[i + 1..];
        if let Some(hit) = match_ahead(map, &path, part, seg, rest, reports) {
            return hit;
        }
        if part.children.contains(seg) {
            path = format!("{path}.{seg}");
            continue;
        }
        if part.pins.contains_key(seg) {
            if last {
                return Ok(Target::Pin {
                    path,
                    pin: seg.clone(),
                    net: part.pins.get(seg).cloned().flatten(),
                });
            }
            return Err(unknown(
                r,
                format!(
                    "`{path}.{seg}` is a pin; it reads its level and voltage as `@{path}.{seg}`, and a quantity such as current is read on a part"
                ),
                scene_reports(map, reports),
            ));
        }
        if last {
            for row in ROWS.iter().filter(|row| row.place == Place::Last) {
                let offered = offer(row.kind, Some(map), &path, part, reports);
                if offered.iter().any(|name| name == seg) {
                    return resolve_kind(row.kind, map, path, part, seg, reports);
                }
                if row.kind == Kind::Quantity && QUANTITIES.iter().any(|q| q.as_str() == seg) {
                    return resolve_kind(Kind::Quantity, map, path, part, seg, reports);
                }
            }
        }
        let reported = one_engine(&path, part, Code::NoReading)
            .map(|engine| reports(&engine))
            .unwrap_or_default();
        return Err(unknown(
            r,
            format!("`{path}` has no pin or part named `{seg}`"),
            names(Some(map), &path, part, &reported),
        ));
    }
    Ok(Target::Part(path))
}

/// A [`Place::Ahead`] row, before a child of the same name. None of [`ROWS`] is `Ahead`.
fn match_ahead(
    map: &RefMap,
    path: &str,
    part: &MapPart,
    seg: &str,
    rest: &[String],
    reports: &dyn Fn(&str) -> Vec<Quantity>,
) -> Option<Result<Target, Error>> {
    for row in ROWS.iter().filter(|row| row.place == Place::Ahead) {
        if part.children.iter().any(|name| name == seg) {
            return None;
        }
        if let Some(hit) = ahead_target(row.kind, map, path, part, seg, rest, reports) {
            return Some(hit);
        }
    }
    None
}

/// What a [`Place::Ahead`] kind resolves to. Each current kind is [`Place::Last`], so this
/// is the arm a later `Ahead` row fills in.
fn ahead_target(
    kind: Kind,
    _map: &RefMap,
    _path: &str,
    _part: &MapPart,
    _seg: &str,
    _rest: &[String],
    _reports: &dyn Fn(&str) -> Vec<Quantity>,
) -> Option<Result<Target, Error>> {
    match kind {
        Kind::Brightness
        | Kind::MatrixBrightness
        | Kind::Digit
        | Kind::Of(_)
        | Kind::Quantity
        | Kind::Param => None,
    }
}

fn resolve_kind(
    kind: Kind,
    map: &RefMap,
    path: String,
    part: &MapPart,
    seg: &str,
    reports: &dyn Fn(&str) -> Vec<Quantity>,
) -> Result<Target, Error> {
    match kind {
        Kind::Brightness => Ok(Target::Brightness { path }),
        Kind::MatrixBrightness => Ok(Target::MatrixBrightness { path }),
        Kind::Digit => Ok(Target::Digit { path }),
        Kind::Of("rgb") => {
            let engine = one_engine(&path, part, Code::NoReading)?;
            Ok(Target::Color {
                path,
                reading: seg.to_string(),
                engine,
            })
        }
        Kind::Of("hz") => Ok(Target::Hertz { path }),
        Kind::Of("angle") => {
            let engine = one_engine(&path, part, Code::NoReading)?;
            Ok(Target::Angle {
                path,
                reading: seg.to_string(),
                engine,
            })
        }
        Kind::Of("screen") => {
            let engine = one_engine(&path, part, Code::NoReading)?;
            Ok(Target::Screen {
                path,
                reading: seg.to_string(),
                engine,
            })
        }
        Kind::Of("text") => {
            let engine = lcd_engine(map, &path)?;
            Ok(Target::Text {
                path,
                reading: seg.to_string(),
                engine,
            })
        }
        Kind::Of("backlight") => {
            let engine = lcd_engine(map, &path)?;
            Ok(Target::Backlight {
                path,
                reading: seg.to_string(),
                engine,
            })
        }
        Kind::Of(_) => Err(Error::new(
            Code::NoReading,
            format!("`{path}.{seg}` is not a reading this orbe reads"),
            "report this with the part".to_string(),
        )),
        Kind::Quantity => {
            let quantity = QUANTITIES
                .iter()
                .copied()
                .find(|q| q.as_str() == seg)
                .expect("the segment is a quantity name");
            let engine = one_engine(&path, part, Code::NoReading)?;
            let reported = reports(&engine);
            if !reported.contains(&quantity) {
                return Err(Error::new(
                    Code::NoReading,
                    format!("the engine reports no `{path}.{seg}`"),
                    reports_hint(&path, &reported),
                ));
            }
            Ok(Target::Quantity {
                path,
                engine,
                quantity,
            })
        }
        Kind::Param => {
            let spec = part
                .params
                .get(seg)
                .cloned()
                .expect("offer listed a param the part declares");
            Ok(Target::Param {
                path,
                param: seg.to_string(),
                spec,
            })
        }
    }
}

/// The part is the one lamp `get` reads as lit, dim or off: `lit` and `dim` are current in
/// amperes, and its one engine reports `i`.
fn lamp(path: &str, part: &MapPart, reports: &dyn Fn(&str) -> Vec<Quantity>) -> bool {
    let amperes = |name: &str| {
        part.readings.get(name).is_some_and(|reading| {
            reading.of == "i"
                && reading
                    .above
                    .as_ref()
                    .is_some_and(|above| above.unit == "A")
        })
    };
    if !(amperes("lit") && amperes("dim")) {
        return false;
    }
    let Ok(engine) = one_engine(path, part, Code::NoReading) else {
        return false;
    };
    reports(&engine).contains(&Quantity::I)
}

/// The segment names `kind` contributes on this part. Empty when it does not apply.
fn offer(
    kind: Kind,
    map: Option<&RefMap>,
    path: &str,
    part: &MapPart,
    reports: &dyn Fn(&str) -> Vec<Quantity>,
) -> Vec<String> {
    match kind {
        Kind::Brightness if part.readings.contains_key("lit") => vec!["brightness".to_string()],
        Kind::Brightness => Vec::new(),
        Kind::MatrixBrightness
            if !part.readings.contains_key("lit")
                && map.is_some_and(|map| has_max7219(map, path)) =>
        {
            vec!["brightness".to_string()]
        }
        Kind::MatrixBrightness => Vec::new(),
        Kind::Digit if digit_reading(part) => vec!["digit".to_string()],
        Kind::Digit => Vec::new(),
        Kind::Of(of) => reading_named(part, of)
            .map(|name| vec![name.to_string()])
            .unwrap_or_default(),
        Kind::Quantity => {
            let Ok(engine) = one_engine(path, part, Code::NoReading) else {
                return Vec::new();
            };
            let reported = reports(&engine);
            QUANTITIES
                .iter()
                .filter(|q| reported.contains(q))
                .map(|q| q.as_str().to_string())
                .collect()
        }
        Kind::Param => part.params.keys().cloned().collect(),
    }
}

/// The name of the part's reading whose `of` is `of`.
fn reading_named<'a>(part: &'a MapPart, of: &str) -> Option<&'a str> {
    part.readings
        .iter()
        .find(|(_, reading)| reading.of == of)
        .map(|(name, _)| name.as_str())
}

/// The flat name of the one engine part a part's own model writes. `code` is the caller's:
/// `no_reading` for a read, `not_settable` for an input.
pub fn one_engine(path: &str, part: &MapPart, code: Code) -> Result<String, Error> {
    match part.engine.as_slice() {
        [one] => Ok(one.name.clone()),
        [] => Err(Error::new(
            code,
            format!("`{path}` has no engine part of its own"),
            if part.children.is_empty() {
                "it is not simulated".to_string()
            } else {
                format!("name one of its parts: {}", part.children.join(", "))
            },
        )),
        many => Err(Error::new(
            code,
            format!("`{path}` is {} engine parts", many.len()),
            format!(
                "a quantity or an input names one engine part; read one of its {}",
                names(None, path, part, &[])
            ),
        )),
    }
}

pub(crate) fn reports_hint(path: &str, reported: &[Quantity]) -> String {
    let names: Vec<&str> = reported.iter().map(|q| q.as_str()).collect();
    match names.as_slice() {
        [] => format!("`{path}` reports no quantity; read one of its pins"),
        [one] => format!("`{path}` reports {one}"),
        [rest @ .., last] => format!("`{path}` reports {} and {last}", rest.join(", ")),
    }
}

fn unknown(r: &Ref, message: String, hint: String) -> Error {
    Error::new(Code::UnknownRef, format!("{r}: {message}"), hint)
}

/// What this scene's parts report, from the same `reports` `resolve` uses. Empty when none do.
fn scene_reports(map: &RefMap, reports: &dyn Fn(&str) -> Vec<Quantity>) -> String {
    let mut found = Vec::new();
    for name in &map.top {
        let Some(part) = map.parts.get(name) else {
            continue;
        };
        let Ok(engine) = one_engine(name, part, Code::NoReading) else {
            continue;
        };
        let reported = reports(&engine);
        if reported.is_empty() {
            continue;
        }
        found.push(reports_hint(name, &reported));
    }
    if found.is_empty() {
        "no part in this scene reports a quantity".to_string()
    } else {
        found.join("; ")
    }
}

/// What a ref can name inside `part`: its pins, its parts, the quantities it reports, and the
/// readings [`ROWS`] offers. `reported` is the caller's list, which may be empty.
pub(crate) fn names(
    map: Option<&RefMap>,
    path: &str,
    part: &MapPart,
    reported: &[Quantity],
) -> String {
    let mut found = Vec::new();
    if !part.pins.is_empty() {
        found.push(format!(
            "pins: {}",
            part.pins.keys().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !part.children.is_empty() {
        found.push(format!("parts: {}", part.children.join(", ")));
    }
    if !reported.is_empty() {
        let names: Vec<&str> = reported.iter().map(|q| q.as_str()).collect();
        found.push(format!("quantities: {}", names.join(", ")));
    }
    let none = Vec::new();
    let reports = |_: &str| none.clone();
    for row in ROWS.iter().filter(|row| row.place == Place::Last) {
        if matches!(row.kind, Kind::Quantity | Kind::Param) {
            continue;
        }
        found.extend(offer(row.kind, map, path, part, &reports));
    }
    let live = live_params(part);
    if !live.is_empty() {
        found.push(format!("live params: {}", live.join(", ")));
    }
    found.join("; ")
}

/// The params of `part` that `set` changes while a session runs, by name.
pub(crate) fn live_params(part: &MapPart) -> Vec<&str> {
    part.params
        .iter()
        .filter(|(_, spec)| spec.live)
        .map(|(name, _)| name.as_str())
        .collect()
}
