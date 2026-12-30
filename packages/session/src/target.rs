//! Refs as written, `@btn1` or `@nano.D13`, and what they name in the reader's map.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use orbe_engine::blob::Blobs;
use orbe_engine::name::Quantity;
use orbe_scene::{MapParam, MapPart, RefMap, word};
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

    /// The scene part it starts at, such as `led1` for `@led1.i`.
    pub fn top(&self) -> &str {
        &self.part
    }

    /// The dotted name with no `@`, such as `led1.i`.
    pub fn path(&self) -> String {
        std::iter::once(self.part.as_str())
            .chain(self.below.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(".")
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
    /// A board's Wi-Fi link, `@board.wifi`, or its address, `@board.wifi.ip`. `engine` is the
    /// one radio chip at `path` or among its descendants.
    Wifi {
        path: String,
        engine: String,
        ip: bool,
    },
}

/// The part states a `digit` reading of its lit segments.
pub(crate) fn digit_reading(part: &MapPart) -> bool {
    part.readings
        .get(word::DIGIT)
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

/// The engine kinds that take a finger: a `touch` event with a point `x`, `y` and `down`.
pub(crate) const TOUCH_KINDS: [&str; 2] = ["cst816", "cst9217"];

/// The part's own engine part when it is a touch controller.
pub(crate) fn touch_engine(part: &MapPart) -> Option<&str> {
    match part.engine.as_slice() {
        [one] if TOUCH_KINDS.contains(&one.kind.as_str()) => Some(one.name.as_str()),
        _ => None,
    }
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

/// The catalog's boards with Wi-Fi, as the hint of a part without it names them.
const WIFI_BOARDS: [&str; 6] = [
    "esp32-devkit-v1",
    "esp32-devkitc-v4",
    "esp32s3-devkitc-1",
    "esp32s3-n16r8-board",
    "jc3636k718",
    "xiao-esp32s3",
];

/// The one Wi-Fi chip (`esp32` or `esp32s3`) at `path` or among its descendants.
pub(crate) fn radio_engine(map: &RefMap, path: &str) -> Result<String, Error> {
    let mut found = Vec::new();
    collect_kind(map, path, "esp32", &mut found);
    collect_kind(map, path, "esp32s3", &mut found);
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(Error::new(
            Code::NoReading,
            format!("`{path}` has no Wi-Fi chip"),
            format!(
                "read `wifi` on a board that has it, such as `@board.wifi`: {}",
                WIFI_BOARDS.join(", ")
            ),
        )),
        many => Err(Error::new(
            Code::NoReading,
            format!("`{path}` holds {} Wi-Fi chips", many.len()),
            "name the part that holds one".to_string(),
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

pub(crate) const QUANTITIES: [Quantity; 9] = [
    Quantity::I,
    Quantity::V,
    Quantity::P,
    Quantity::Ib,
    Quantity::Ic,
    Quantity::Id,
    Quantity::Iin,
    Quantity::Iout,
    Quantity::Rpm,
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
    /// `wifi`, and `ip` under it, on a part that holds one radio chip.
    Wifi,
}

struct Row {
    place: Place,
    kind: Kind,
}

/// The readings a ref can name, in the order `resolve` tries them.
const ROWS: &[Row] = &[
    Row {
        place: Place::Ahead,
        kind: Kind::Wifi,
    },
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

/// What `orbe get` can read on one part. The printed line writes `<name>` for the part's
/// name in a scene, so a pasted catalog id is not a ref.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reads {
    /// Words after the bare ref, such as `lit, dim or off`. Absent when that ref has none.
    pub state: Option<String>,
    /// `get @<name>` itself prints a reading.
    pub bare: bool,
    /// Inner parts that `get` reads on their own, such as `("card", Some("its files"))`.
    pub inner: Vec<(String, Option<String>)>,
    /// Segments that resolve under the part. Hole pins are left out.
    pub segments: Vec<String>,
    /// How many of `segments`, at its end, are pins.
    pub pins: usize,
    /// One hole pin. The other holes read the same way. Absent when the part has no holes.
    pub hole: Option<String>,
    /// The touch controllers inside the part, by their path below it, such as `tp`, which
    /// `press` and `release` take a finger on.
    pub touch: Vec<String>,
}

/// A part with more pins than this reads them as one pattern on its card.
const PINS_LISTED: usize = 4;

/// The placeholder a part card uses for the name a scene gives the part.
const SCENE_NAME: &str = "<name>";

/// How many parts a pin's quantity hint names before it counts the rest.
const HINT_PARTS: usize = 5;

/// Words `get` reads on the pin ref itself, in the order the refusal names them.
/// A further segment such as `@nano.D9.voltage` is not how a pin is read.
/// The match ignores case, so `Level` is `level`.
const PIN_WORDS: [&str; 2] = ["level", "voltage"];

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
    let inner: Vec<(String, Option<String>)> = inner_cards(map, path)
        .into_iter()
        .map(|below| (below, Some("its files".to_string())))
        .collect();
    segments.extend(inner_live_params(map, path));
    let holes: BTreeSet<&str> = part.holes.iter().map(String::as_str).collect();
    let rows = segments.len();
    for pin in part.pins.keys() {
        if !holes.contains(pin.as_str()) {
            segments.push(pin.clone());
        }
    }
    let (bare, state) = own_reading(map, path, part, reports);
    let below = format!("{path}.");
    let touch = std::iter::once((path, part))
        .chain(
            map.parts
                .iter()
                .filter(|(name, _)| name.starts_with(&below))
                .map(|(name, part)| (name.as_str(), part)),
        )
        .filter(|(_, part)| touch_engine(part).is_some())
        .map(|(name, _)| name.strip_prefix(&below).unwrap_or("").to_string())
        .collect();
    let pins = segments.len() - rows;
    Reads {
        state,
        bare,
        inner,
        segments,
        pins,
        hole: part.holes.first().cloned(),
        touch,
    }
}

/// The engine part and field a live param targets, so a child's live param that an ancestor
/// already exposes under its own name is not listed twice.
fn param_target<'a>(part: &'a MapPart, spec: &'a MapParam) -> Option<(&'a str, &'a str)> {
    let field = spec.field.as_deref()?;
    let engine = match spec.engine.as_deref() {
        Some(engine) => engine,
        None => match part.engine.as_slice() {
            [one] => one.name.as_str(),
            _ => return None,
        },
    };
    Some((engine, field))
}

/// Relative paths below `path` of inner parts that are SD cards, in path order.
pub(crate) fn inner_cards(map: &RefMap, path: &str) -> Vec<String> {
    let below = format!("{path}.");
    map.parts
        .iter()
        .filter(|(name, _)| name.starts_with(&below))
        .filter(|(_, child)| crate::live::card::engine(child).is_some())
        .map(|(name, _)| name.strip_prefix(&below).unwrap_or("").to_string())
        .collect()
}

/// Relative `<child>.<param>` paths of live params on inner parts under `path` that are not
/// already exposed by a live param on `path` or a shallower ancestor.
pub(crate) fn inner_live_params(map: &RefMap, path: &str) -> Vec<String> {
    let mut covered: BTreeSet<(&str, &str)> = BTreeSet::new();
    if let Some(part) = map.parts.get(path) {
        for param in live_params(part) {
            if let Some(target) = part.params.get(param).and_then(|s| param_target(part, s)) {
                covered.insert(target);
            }
        }
    }
    let below = format!("{path}.");
    let mut found = Vec::new();
    for (name, child) in &map.parts {
        let Some(rel) = name.strip_prefix(&below) else {
            continue;
        };
        for param in live_params(child) {
            let target = child
                .params
                .get(param)
                .and_then(|spec| param_target(child, spec));
            if let Some(target) = target
                && !covered.insert(target)
            {
                continue;
            }
            found.push(format!("{rel}.{param}"));
        }
    }
    found
}

/// Whether `get` on the part itself prints a reading, and the words in parentheses when it
/// has them. A module whose screen sits on a part inside it still prints that screen.
fn own_reading(
    map: &RefMap,
    path: &str,
    part: &MapPart,
    reports: &dyn Fn(&str) -> Vec<Quantity>,
) -> (bool, Option<String>) {
    if lamp(path, part, reports) {
        return (true, Some("lit, dim or off".to_string()));
    }
    if part
        .readings
        .values()
        .any(|reading| reading.of == "contact")
    {
        return (true, Some("closed or open".to_string()));
    }
    if crate::live::card::engine(part).is_some() {
        return (true, Some("its files".to_string()));
    }
    let bare = digit_ready(map, path)
        || (text_reading(part).is_some() && lcd_engine(map, path).is_ok())
        || !screen_engines(map, path).is_empty()
        || (rgb_reading(part).is_some() && one_engine(path, part, Code::NoReading).is_ok())
        || (angle_reading(part).is_some() && one_engine(path, part, Code::NoReading).is_ok())
        || hz_ready(path, part, reports)
        || one_engine(path, part, Code::NoReading).is_ok_and(|engine| !reports(&engine).is_empty());
    (bare, None)
}

/// The seven segment lamps `get` reads for a digit. Absent when the part states no digit.
fn digit_ready(map: &RefMap, path: &str) -> bool {
    digit_reading(&map.parts[path])
        && crate::digit::LETTERS.iter().all(|letter| {
            map.parts
                .contains_key(&format!("{path}.{}", crate::digit::segment(letter)))
        })
}

/// A frequency reading `get` can average: one engine, and it reports voltage.
fn hz_ready(path: &str, part: &MapPart, reports: &dyn Fn(&str) -> Vec<Quantity>) -> bool {
    hz_reading(part).is_some()
        && one_engine(path, part, Code::NoReading)
            .is_ok_and(|engine| reports(&engine).contains(&Quantity::V))
}

/// The refs [`reads`] names, with `<name>` standing in for the part's name in a scene.
pub fn read_refs(reads: &Reads) -> Vec<String> {
    let mut refs = Vec::new();
    if reads.bare {
        refs.push(format!("@{SCENE_NAME}"));
    }
    for (below, _) in &reads.inner {
        refs.push(format!("@{SCENE_NAME}.{below}"));
    }
    for seg in &reads.segments {
        refs.push(format!("@{SCENE_NAME}.{seg}"));
    }
    if let Some(pin) = &reads.hole {
        refs.push(format!("@{SCENE_NAME}.{pin}"));
    }
    refs
}

/// One short line of the refs [`reads`] named. Empty when the part has nothing to read.
pub fn read_line(reads: &Reads) -> String {
    let mut shown = Vec::new();
    if reads.bare {
        match &reads.state {
            Some(state) => shown.push(format!("`@{SCENE_NAME}` ({state})")),
            None => shown.push(format!("`@{SCENE_NAME}`")),
        }
    }
    for (below, state) in &reads.inner {
        match state {
            Some(state) => shown.push(format!("`@{SCENE_NAME}.{below}` ({state})")),
            None => shown.push(format!("`@{SCENE_NAME}.{below}`")),
        }
    }
    // A board's many pins read one way, so they print as one pattern.
    let listed = if reads.pins > PINS_LISTED {
        reads.segments.len() - reads.pins
    } else {
        reads.segments.len()
    };
    for seg in &reads.segments[..listed] {
        shown.push(format!("`@{SCENE_NAME}.{seg}`"));
    }
    if listed < reads.segments.len() {
        shown.push(format!("`@{SCENE_NAME}.<pin>` for each pin below"));
    }
    if let Some(pin) = &reads.hole {
        shown.push(format!("`@{SCENE_NAME}.{pin}` and its other holes"));
    }
    let touched: Vec<String> = reads
        .touch
        .iter()
        .map(|below| {
            if below.is_empty() {
                format!("`@{SCENE_NAME} <x> <y>`")
            } else {
                format!("`@{SCENE_NAME}.{below} <x> <y>`")
            }
        })
        .collect();
    let mut line = String::new();
    if !shown.is_empty() {
        line = format!(
            "read with `orbe get`, with {SCENE_NAME} the part's name in your scene: {}",
            shown.join(", ")
        );
    }
    if !touched.is_empty() {
        if !line.is_empty() {
            line.push('\n');
        }
        line.push_str(&format!(
            "touch with `orbe press`, a point in the controller's own coordinates, and lift with `orbe release`: {}",
            touched.join(", ")
        ));
    }
    line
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
        if let Some(hit) = match_ahead(r, map, &path, part, seg, rest, reports) {
            return hit;
        }
        if part.children.contains(seg) {
            path = format!("{path}.{seg}");
            continue;
        }
        if let Some(hit) = model_entry(map, &path, part, seg, rest, reports) {
            return hit;
        }
        if part.pins.contains_key(seg) {
            if last {
                return Ok(Target::Pin {
                    path,
                    pin: seg.clone(),
                    net: part.pins.get(seg).cloned().flatten(),
                });
            }
            return Err(refused_pin_tail(map, reports, r, &path, seg, rest));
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
        let reported = quantity_engine(map, &path, part)
            .map(|engine| reports(&engine))
            .unwrap_or_default();
        return Err(unknown(
            r,
            format!("`{path}` has no pin or part named `{seg}`"),
            names(Some(map), &path, part, &reported, reports),
        ));
    }
    Ok(Target::Part(path))
}

/// A quantity of one entry of a part whose `model` holds several, such as `@bench.supply.i`
/// for its `supply` entry. `None` when `seg` names no such entry or `rest` is not one
/// quantity.
fn model_entry(
    map: &RefMap,
    path: &str,
    part: &MapPart,
    seg: &str,
    rest: &[String],
    reports: &dyn Fn(&str) -> Vec<Quantity>,
) -> Option<Result<Target, Error>> {
    let [name] = rest else { return None };
    let engine = format!("{}__{seg}", path.replace('.', "__"));
    if part.engine.len() < 2 || !part.engine.iter().any(|e| e.name == engine) {
        return None;
    }
    let quantity = QUANTITIES.iter().copied().find(|q| q.as_str() == name)?;
    let entry = format!("{path}.{seg}");
    let reported = reports(&engine);
    if !reported.contains(&quantity) {
        return Some(Err(Error::new(
            Code::NoReading,
            format!("the engine reports no `{entry}.{name}`"),
            missing_quantity_hint(Some(map), &entry, part, &reported, reports),
        )));
    }
    Some(Ok(Target::Quantity {
        path: entry,
        engine,
        quantity,
    }))
}

/// A [`Place::Ahead`] row, before a child of the same name.
fn match_ahead(
    r: &Ref,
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
        if let Some(hit) = ahead_target(row.kind, r, map, path, part, seg, rest, reports) {
            return Some(hit);
        }
    }
    None
}

/// What a [`Place::Ahead`] kind resolves to. `None` when `seg` is not its word.
#[allow(clippy::too_many_arguments)]
fn ahead_target(
    kind: Kind,
    r: &Ref,
    map: &RefMap,
    path: &str,
    _part: &MapPart,
    seg: &str,
    rest: &[String],
    _reports: &dyn Fn(&str) -> Vec<Quantity>,
) -> Option<Result<Target, Error>> {
    match kind {
        Kind::Wifi if seg == word::WIFI => {
            let ip = match rest {
                [] => false,
                [one] if one == "ip" => true,
                _ => {
                    return Some(Err(unknown(
                        r,
                        format!("`{path}.wifi` has only `ip` below it"),
                        format!("read `@{path}.wifi` or `@{path}.wifi.ip`"),
                    )));
                }
            };
            Some(radio_engine(map, path).map(|engine| Target::Wifi {
                path: path.to_string(),
                engine,
                ip,
            }))
        }
        Kind::Wifi
        | Kind::Brightness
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
            let engine = quantity_engine(map, &path, part)?;
            let reported = reports(&engine);
            if !reported.contains(&quantity) {
                return Err(Error::new(
                    Code::NoReading,
                    format!("the engine reports no `{path}.{seg}`"),
                    missing_quantity_hint(Some(map), &path, part, &reported, reports),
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
        Kind::Wifi => radio_engine(map, &path).map(|engine| Target::Wifi {
            path,
            engine,
            ip: false,
        }),
    }
}

/// The part is the one lamp `get` reads as lit, dim or off: `lit` and `dim` are current in
/// amperes, and its one engine reports `i`.
///
/// This does not call [`one_engine`]. That builds its hint through [`names`], and [`names`]
/// asks [`lamp`] whether `brightness` resolves.
fn lamp(_path: &str, part: &MapPart, reports: &dyn Fn(&str) -> Vec<Quantity>) -> bool {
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
    let [one] = part.engine.as_slice() else {
        return false;
    };
    reports(&one.name).contains(&Quantity::I)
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
        // A param the part file names `brightness` keeps its name, as a pin or an inner part does.
        Kind::Brightness | Kind::MatrixBrightness if part.params.contains_key("brightness") => {
            Vec::new()
        }
        Kind::Brightness if part.readings.contains_key("lit") => word_vec(Kind::Brightness),
        Kind::Brightness => Vec::new(),
        Kind::MatrixBrightness
            if !part.readings.contains_key("lit")
                && map.is_some_and(|map| has_max7219(map, path)) =>
        {
            word_vec(Kind::MatrixBrightness)
        }
        Kind::MatrixBrightness => Vec::new(),
        Kind::Digit if digit_reading(part) => word_vec(Kind::Digit),
        Kind::Digit => Vec::new(),
        Kind::Of(of) => reading_named(part, of)
            .map(|name| vec![name.to_string()])
            .unwrap_or_default(),
        Kind::Quantity => {
            // The engine part `resolve_kind` reads, so a cable offers the quantities of the
            // one source inside it.
            let engine = match map {
                Some(map) => quantity_engine(map, path, part),
                None => one_engine(path, part, Code::NoReading),
            };
            let Ok(engine) = engine else {
                return Vec::new();
            };
            let reported = reports(&engine);
            QUANTITIES
                .iter()
                .filter(|q| reported.contains(q))
                .map(|q| q.as_str().to_string())
                .collect()
        }
        Kind::Param => {
            let mut params: Vec<(&str, usize)> = part
                .params
                .iter()
                .map(|(name, spec)| (name.as_str(), spec.input_index.unwrap_or(usize::MAX)))
                .collect();
            params.sort_by(|(a_name, a_idx), (b_name, b_idx)| {
                a_idx.cmp(b_idx).then_with(|| a_name.cmp(b_name))
            });
            params
                .into_iter()
                .map(|(name, _)| name.to_string())
                .collect()
        }
        // `resolve` reads `wifi` ahead of the children, and the listings name only `Last` rows.
        Kind::Wifi => Vec::new(),
    }
}

/// The name of the part's reading whose `of` is `of`.
fn reading_named<'a>(part: &'a MapPart, of: &str) -> Option<&'a str> {
    part.readings
        .iter()
        .find(|(_, reading)| reading.of == of)
        .map(|(name, _)| name.as_str())
}

/// The engine part a quantity on `path` reads: the one its own model writes, or, for a part
/// with none of its own that holds exactly one engine part inside it, that one. So `@usb.i` on
/// a USB cable reads the current of the host's source inside it.
fn quantity_engine(map: &RefMap, path: &str, part: &MapPart) -> Result<String, Error> {
    if part.engine.is_empty() {
        let below = format!("{path}.");
        let mut inside = map
            .parts
            .iter()
            .filter(|(name, _)| name.starts_with(&below))
            .flat_map(|(_, part)| &part.engine);
        if let (Some(one), None) = (inside.next(), inside.next()) {
            return Ok(one.name.clone());
        }
    }
    one_engine(path, part, Code::NoReading)
}

/// The flat name of the one engine part a part's own model writes. `code` is the caller's:
/// `no_reading` for a read, `not_settable` for an input.
pub fn one_engine(path: &str, part: &MapPart, code: Code) -> Result<String, Error> {
    match part.engine.as_slice() {
        [one] => Ok(one.name.clone()),
        [] => Err(Error::new(
            code,
            format!("`{path}` has no engine part of its own"),
            if let Some(why) = &part.open {
                format!("it joins nothing, because {why}")
            } else if part.children.is_empty() {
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
                names(None, path, part, &[], &|_| Vec::new())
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

/// Hint for a part whose one engine does not report the asked quantity: what it does report,
/// plus its own readings and child parts (or its pins and readings when it reports no quantity).
pub(crate) fn missing_quantity_hint(
    map: Option<&RefMap>,
    path: &str,
    part: &MapPart,
    reported: &[Quantity],
    reports: &dyn Fn(&str) -> Vec<Quantity>,
) -> String {
    if reported.is_empty() {
        let offered = names(map, path, part, &[], reports);
        if offered.is_empty() {
            return format!("`{path}` reports no quantity");
        }
        return format!("`{path}` reports no quantity; read one of its {offered}");
    }
    let mut out = vec![reports_hint(path, reported)];
    if !part.children.is_empty() {
        out.push(format!("parts: {}", part.children.join(", ")));
    }
    let readings = part_readings(map, path, part, reports);
    if !readings.is_empty() {
        out.push(format!("readings: {}", readings.join(", ")));
    }
    out.join("; ")
}

fn unknown(r: &Ref, message: String, hint: String) -> Error {
    Error::new(Code::UnknownRef, format!("{r}: {message}"), hint)
}

/// Parts `get` can name, one level at a time. The scene's top-level parts come first, in
/// scene order, then each deeper level, so a part is listed before the parts inside it.
fn part_paths(map: &RefMap) -> Vec<String> {
    let mut out = Vec::new();
    let mut level = map.top.clone();
    while !level.is_empty() {
        let mut next = Vec::new();
        for path in &level {
            let Some(part) = map.parts.get(path) else {
                continue;
            };
            out.push(path.clone());
            for child in &part.children {
                next.push(format!("{path}.{child}"));
            }
        }
        level = next;
    }
    out
}

/// A word after a pin. [`PIN_WORDS`] match in any case and name the pin. A quantity keeps the
/// scene hint. Anything else names the pin and `orbe part` only. A pin ref does not always
/// print a level, so none of these says that it does.
fn refused_pin_tail(
    map: &RefMap,
    reports: &dyn Fn(&str) -> Vec<Quantity>,
    r: &Ref,
    path: &str,
    seg: &str,
    rest: &[String],
) -> Error {
    let asked = rest.first().map(String::as_str).unwrap_or("");
    let pin = format!("`{path}.{seg}` is a pin, read as `@{path}.{seg}`");
    if PIN_WORDS
        .iter()
        .any(|word| word.eq_ignore_ascii_case(asked))
    {
        return unknown(r, format!("{pin}."), String::new());
    }
    // `I` is the quantity `i`. The tables store the lower-case name.
    if let Some(quantity) = QUANTITIES
        .iter()
        .copied()
        .find(|q| q.as_str().eq_ignore_ascii_case(asked))
    {
        return unknown(
            r,
            format!("{pin}, and a quantity such as current is read on a part"),
            scene_reports(map, reports, path, quantity, asked),
        );
    }
    unknown(
        r,
        format!("{pin}. `orbe part <ID>` lists what a part reads."),
        String::new(),
    )
}

/// The segment a [`ROWS`] kind names when that segment does not depend on the part.
/// [`offer`] uses this for `brightness` and `digit`. A [`Kind::Of`] row's word is its `of`.
fn fixed_word(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Brightness | Kind::MatrixBrightness => Some("brightness"),
        Kind::Digit => Some(word::DIGIT),
        Kind::Of(of) => Some(of),
        Kind::Wifi => Some(word::WIFI),
        Kind::Quantity | Kind::Param => None,
    }
}

fn word_vec(kind: Kind) -> Vec<String> {
    fixed_word(kind)
        .map(|word| vec![word.to_string()])
        .unwrap_or_default()
}

/// Parts in this scene that report `quantity`, by the ref `get` accepts. `own` is the part
/// the pin belongs to, and it comes first when it reports that quantity. At most
/// [`HINT_PARTS`] are named.
fn scene_reports(
    map: &RefMap,
    reports: &dyn Fn(&str) -> Vec<Quantity>,
    own: &str,
    quantity: Quantity,
    asked: &str,
) -> String {
    let mut matched = Vec::new();
    for name in part_paths(map) {
        let Some(part) = map.parts.get(&name) else {
            continue;
        };
        let Ok(engine) = one_engine(&name, part, Code::NoReading) else {
            continue;
        };
        let reported = reports(&engine);
        if reported.contains(&quantity) {
            matched.push((name, reported));
        }
    }
    if let Some(index) = matched.iter().position(|(name, _)| name == own) {
        let found = matched.remove(index);
        matched.insert(0, found);
    }
    if matched.is_empty() {
        return format!("no part in this scene reports `{asked}`");
    }
    let shown = matched.len().min(HINT_PARTS);
    let mut lines: Vec<String> = matched[..shown]
        .iter()
        .map(|(name, reported)| reports_hint(name, reported))
        .collect();
    let more = matched.len() - shown;
    if more > 0 {
        lines.push(format!("and {more} more"));
    }
    lines.join("; ")
}

/// What a ref can name inside `part`: its pins, its parts, the quantities it reports, and the
/// readings [`ROWS`] offers. `reported` is the caller's list, which may be empty.
pub(crate) fn names(
    map: Option<&RefMap>,
    path: &str,
    part: &MapPart,
    reported: &[Quantity],
    reports: &dyn Fn(&str) -> Vec<Quantity>,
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
    found.extend(part_readings(map, path, part, reports));
    let live = live_params(part);
    if !live.is_empty() {
        found.push(format!("live params: {}", live.join(", ")));
    }
    found.join("; ")
}

/// The non-quantity readings [`ROWS`] offers on `part`.
fn part_readings(
    map: Option<&RefMap>,
    path: &str,
    part: &MapPart,
    reports: &dyn Fn(&str) -> Vec<Quantity>,
) -> Vec<String> {
    let mut found = Vec::new();
    for row in ROWS.iter().filter(|row| row.place == Place::Last) {
        if matches!(row.kind, Kind::Quantity | Kind::Param) {
            continue;
        }
        // A `lit` reading offers `brightness`, and `get` reads it only for the one lamp.
        // An RGB LED states `lit` and is three engine parts, so that ref does not resolve.
        if row.kind == Kind::Brightness && !lamp(path, part, reports) {
            continue;
        }
        found.extend(offer(row.kind, map, path, part, reports));
    }
    found
}

/// The params of `part` that `set` changes while a session runs, in `Device::INPUTS` order then
/// by name.
pub(crate) fn live_params(part: &MapPart) -> Vec<&str> {
    let mut params: Vec<(&str, usize)> = part
        .params
        .iter()
        .filter(|(_, spec)| spec.live)
        .map(|(name, spec)| (name.as_str(), spec.input_index.unwrap_or(usize::MAX)))
        .collect();
    params.sort_by(|(a_name, a_idx), (b_name, b_idx)| {
        a_idx.cmp(b_idx).then_with(|| a_name.cmp(b_name))
    });
    params.into_iter().map(|(name, _)| name).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use orbe_engine::name::Quantity;
    use orbe_scene::{MapParam, MapPart, Reading};

    use super::{Kind, missing_quantity_hint, offer};

    fn sample_part(children: &[&str], readings: &[(&str, &str)]) -> MapPart {
        MapPart {
            pins: BTreeMap::from([
                ("GND".to_string(), Some("GND".to_string())),
                ("SIG".to_string(), Some("n1".to_string())),
            ]),
            children: children.iter().map(|s| (*s).to_string()).collect(),
            readings: readings
                .iter()
                .map(|(name, of)| {
                    (
                        (*name).to_string(),
                        Reading {
                            of: (*of).to_string(),
                            above: None,
                        },
                    )
                })
                .collect(),
            ..MapPart::default()
        }
    }

    /// Each catalog board that arduino-cli's `esp32` core builds for has Wi-Fi.
    #[test]
    fn the_wifi_hint_names_each_board_of_the_catalog_that_has_it() {
        let parts = concat!(env!("CARGO_MANIFEST_DIR"), "/../../parts");
        let mut boards: Vec<String> = std::fs::read_dir(parts)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|dir| {
                let text = std::fs::read_to_string(dir.join("part.jsonc")).unwrap_or_default();
                let part = orbe_scene::read_value(&text).unwrap_or_default();
                let fqbn = part["load"]["fqbn"].as_str();
                fqbn.is_some_and(|fqbn| fqbn.starts_with("esp32:"))
            })
            .map(|dir| dir.file_name().unwrap().to_str().unwrap().to_string())
            .collect();
        boards.sort();
        assert_eq!(boards, super::WIFI_BOARDS);
    }

    /// A part's own param is read by its name, also where a light would offer the word.
    #[test]
    fn a_param_named_brightness_keeps_its_name() {
        let mut part = sample_part(&[], &[("lit", "i"), ("dim", "i")]);
        let words = |part: &MapPart| offer(Kind::Brightness, None, "dev", part, &|_| Vec::new());
        assert_eq!(words(&part), ["brightness"]);
        part.params
            .insert("brightness".to_string(), MapParam::default());
        assert_eq!(words(&part), [""; 0]);
    }

    #[test]
    fn missing_quantity_hint_lists_readings_and_children() {
        let part = sample_part(&["sub_a", "sub_b"], &[("angle", "angle")]);
        assert_eq!(
            missing_quantity_hint(None, "dev", &part, &[], &|_| Vec::new()),
            "`dev` reports no quantity; read one of its pins: GND, SIG; parts: sub_a, sub_b; angle"
        );
        assert_eq!(
            missing_quantity_hint(
                None,
                "dev",
                &part,
                &[Quantity::I, Quantity::V, Quantity::P],
                &|_| Vec::new()
            ),
            "`dev` reports i, v and p; parts: sub_a, sub_b; readings: angle"
        );
    }
}
