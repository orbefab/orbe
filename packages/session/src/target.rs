//! Refs as written, `@btn1` or `@nano.D13`, and what they name in the reader's map.

use std::fmt;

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

/// The name of the part's reading `"of": "backlight"`, whether its LCD backlight is lit.
pub(crate) fn backlight_reading(part: &MapPart) -> Option<&str> {
    part.readings
        .iter()
        .find(|(_, reading)| reading.of == "backlight")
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

/// The one Wi-Fi chip (`esp32s3`) at `path` or among its descendants.
pub(crate) fn radio_engine(map: &RefMap, path: &str) -> Result<String, Error> {
    let mut found = Vec::new();
    collect_kind(map, path, "esp32s3", &mut found);
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(Error::new(
            Code::NoReading,
            format!("`{path}` has no Wi-Fi chip"),
            "read `wifi` on a board with an ESP32-S3, such as `@board.wifi`".to_string(),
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

/// Walks one instance per segment from the scene. The last segment may also be a pin or a
/// quantity. `reports` lists the quantities the engine reports for an engine part.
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
        if seg == "wifi" && !part.children.contains(seg) {
            let rest = &r.below[i + 1..];
            let ip = match rest {
                [] => false,
                [one] if one == "ip" => true,
                _ => {
                    return Err(unknown(
                        r,
                        format!("`{path}.wifi` has only `ip` below it"),
                        format!("read `@{path}.wifi` or `@{path}.wifi.ip`"),
                    ));
                }
            };
            let engine = radio_engine(map, &path)?;
            return Ok(Target::Wifi { path, engine, ip });
        }
        if part.children.contains(seg) {
            path = format!("{path}.{seg}");
            continue;
        }
        if last && let Some(net) = part.pins.get(seg) {
            return Ok(Target::Pin {
                path,
                pin: seg.clone(),
                net: net.clone(),
            });
        }
        if last && seg == "brightness" && part.readings.contains_key("lit") {
            return Ok(Target::Brightness { path });
        }
        if last && seg == "brightness" && has_max7219(map, &path) {
            return Ok(Target::MatrixBrightness { path });
        }
        if last && seg == "digit" && digit_reading(part) {
            return Ok(Target::Digit { path });
        }
        if last && rgb_reading(part) == Some(seg.as_str()) {
            let engine = one_engine(&path, part, Code::NoReading)?;
            return Ok(Target::Color {
                path,
                reading: seg.clone(),
                engine,
            });
        }
        if last && hz_reading(part) == Some(seg.as_str()) {
            return Ok(Target::Hertz { path });
        }
        if last && angle_reading(part) == Some(seg.as_str()) {
            let engine = one_engine(&path, part, Code::NoReading)?;
            return Ok(Target::Angle {
                path,
                reading: seg.clone(),
                engine,
            });
        }
        if last && screen_reading(part) == Some(seg.as_str()) {
            let engine = one_engine(&path, part, Code::NoReading)?;
            return Ok(Target::Screen {
                path,
                reading: seg.clone(),
                engine,
            });
        }
        if last && text_reading(part) == Some(seg.as_str()) {
            let engine = lcd_engine(map, &path)?;
            return Ok(Target::Text {
                path,
                reading: seg.clone(),
                engine,
            });
        }
        if last && backlight_reading(part) == Some(seg.as_str()) {
            let engine = lcd_engine(map, &path)?;
            return Ok(Target::Backlight {
                path,
                reading: seg.clone(),
                engine,
            });
        }
        if last && let Some(&quantity) = QUANTITIES.iter().find(|q| q.as_str() == seg) {
            let engine = one_engine(&path, part, Code::NoReading)?;
            let reported = reports(&engine);
            if !reported.contains(&quantity) {
                return Err(Error::new(
                    Code::NoReading,
                    format!("the engine reports no `{path}.{seg}`"),
                    reports_hint(&path, &reported),
                ));
            }
            return Ok(Target::Quantity {
                path,
                engine,
                quantity,
            });
        }
        if last && let Some(spec) = part.params.get(seg) {
            return Ok(Target::Param {
                path,
                param: seg.clone(),
                spec: spec.clone(),
            });
        }
        let reported = one_engine(&path, part, Code::NoReading)
            .map(|engine| reports(&engine))
            .unwrap_or_default();
        return Err(unknown(
            r,
            format!("`{path}` has no pin or part named `{seg}`"),
            names(part, &reported),
        ));
    }
    Ok(Target::Part(path))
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
                names(part, &[])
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

/// What a ref can name inside `part`: its pins, its parts and the quantities it reports.
pub(crate) fn names(part: &MapPart, reported: &[Quantity]) -> String {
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
    if part.readings.contains_key("lit") {
        found.push("brightness".to_string());
    }
    if digit_reading(part) {
        found.push("digit".to_string());
    }
    if let Some(reading) = rgb_reading(part) {
        found.push(reading.to_string());
    }
    if let Some(reading) = hz_reading(part) {
        found.push(reading.to_string());
    }
    if let Some(reading) = angle_reading(part) {
        found.push(reading.to_string());
    }
    if let Some(reading) = screen_reading(part) {
        found.push(reading.to_string());
    }
    if let Some(reading) = text_reading(part) {
        found.push(reading.to_string());
    }
    if let Some(reading) = backlight_reading(part) {
        found.push(reading.to_string());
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
