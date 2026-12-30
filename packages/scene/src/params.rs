//! A param's value, as an instance or a default writes it, turned into what it sets in the
//! part's model.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use orbe_engine::blob::Blobs;
use serde_json::{Map, Value, json};

use crate::diagnostic::Code;
use crate::files::Files;
use crate::model::{FileAs, ParamDecl, ParamKind, Range};
use crate::name::did_you_mean;
use crate::syntax::Node;
use crate::units::{self, Unit};

/// A param value on its way to the part that sets it, with where it was written.
#[derive(Clone)]
pub(crate) struct Arg {
    pub(crate) node: Node,
    /// The param the file sets, such as `nano.firmware`, for messages.
    pub(crate) site: String,
    /// The folder of the file that wrote it, for a file param's path.
    pub(crate) dir: PathBuf,
    /// The catalog part whose folder holds this file, when the path is that part's default.
    /// A Block's copy is not on disk, so the file is read from the catalog. None reads `dir`.
    pub(crate) catalog: Option<String>,
    /// Set by an instance, not a declaration's default.
    pub(crate) explicit: bool,
}

pub(crate) type Converted = Result<Vec<(String, Value)>, (Code, String, String)>;

pub(crate) fn fail(message: impl Into<String>, hint: impl Into<String>) -> (Code, String, String) {
    (Code::Param, message.into(), hint.into())
}

/// The pointers a param's value sets in the model, and what goes at each. A blob param's bytes
/// go into `blobs`, under their SHA-256. A file param reads only inside `home`, the folder
/// `Project::home` gives for the file that wrote it. `card` is the model's `blocks`, for a folder
/// that goes on a card.
pub(crate) fn convert(
    files: &Files,
    decl: &ParamDecl,
    arg: &Arg,
    home: &Path,
    card: Option<u32>,
    blobs: &mut Blobs,
) -> Converted {
    let node = &arg.node;
    let pointer = decl.sets.clone().unwrap_or_default();
    match &decl.kind {
        ParamKind::Number { unit, range } => {
            if node.is_null() {
                return if let Some(off) = &decl.turns_off {
                    Ok(vec![(off.clone(), Value::Null)])
                } else if decl.off_by_default() {
                    Ok(vec![(pointer, Value::Null)])
                } else {
                    Err(fail(
                        "null is not a value",
                        format!("write a number, such as {}", unit.example()),
                    ))
                };
            }
            number(*unit, *range, node).map(|v| vec![(pointer, v)])
        }
        ParamKind::Bool => {
            let Some(value) = node.bool() else {
                return Err(fail(
                    format!("expected true or false, found {}", node.what()),
                    "write true or false",
                ));
            };
            let wire = if decl.live.is_some() {
                json!({ "value": if value { 1.0 } else { 0.0 }, "unit": "1" })
            } else {
                Value::Bool(value)
            };
            Ok(vec![(pointer, wire)])
        }
        ParamKind::Choice(choices) => {
            let names: Vec<&str> = choices.iter().map(|(n, _)| n.as_str()).collect();
            let chosen = node
                .str()
                .and_then(|s| choices.iter().find(|(n, _)| n == s));
            match chosen {
                Some((_, sets)) => Ok(sets
                    .iter()
                    .map(|(p, v)| (p.clone(), v.to_value()))
                    .collect()),
                None => {
                    let written = node
                        .str()
                        .map_or_else(|| node.what().to_string(), |s| format!("`{s}`"));
                    let hint = node
                        .str()
                        .map(|s| did_you_mean(s, names.iter().copied(), ""))
                        .unwrap_or_default();
                    Err(fail(
                        format!("{written} is not a choice of `{}`", decl.name),
                        format!("{hint}the choices: {}", names.join(", ")),
                    ))
                }
            }
        }
        ParamKind::File(FileAs::Fat32) => {
            let items = if node.is_null() {
                Vec::new()
            } else {
                let Some(rel) = node.str() else {
                    return Err(fail(
                        format!("a folder param takes a path, found {}", node.what()),
                        "write the path of a folder, relative to the file that sets it",
                    ));
                };
                crate::card::items(files, home, &arg.dir, rel)?
            };
            let image = crate::card::image(card, node.str().unwrap_or_default(), &items)?;
            Ok(vec![(pointer, blob(blobs, image))])
        }
        ParamKind::File(file_as) => {
            let Some(rel) = node.str() else {
                return Err(fail(
                    format!("a file param takes a path, found {}", node.what()),
                    "write a path relative to the file that sets it",
                ));
            };
            let bytes = match &arg.catalog {
                Some(id) => catalog_bytes(files, id, rel),
                None => match read_in_home(files, home, &arg.dir, rel) {
                    Some(Ok(bytes)) => Some(bytes),
                    Some(Err(error)) if no_file(&error) => None,
                    Some(Err(error)) => return Err(unread(rel, &error)),
                    None => return Err(fail(outside_message(rel), OUTSIDE_HINT)),
                },
            };
            match bytes {
                Some(bytes) if *file_as == FileAs::Blob => Ok(vec![(pointer, blob(blobs, bytes))]),
                // A control character but a tab or a line end is no text a part reads, and
                // JSON writes each as six bytes, so the netlist stays at most twice the file.
                Some(bytes) => match String::from_utf8(bytes) {
                    Ok(text) if !text.bytes().any(not_text) => {
                        Ok(vec![(pointer, Value::String(text))])
                    }
                    Ok(_) => Err(fail(
                        format!("`{rel}` is not text"),
                        "save it as UTF-8 text, with no control character but a tab or a line end",
                    )),
                    Err(_) => Err(fail(
                        format!("`{rel}` is not text"),
                        "save it as UTF-8 text",
                    )),
                },
                None => Err((
                    Code::FirmwareMissing,
                    format!("no file at `{rel}`"),
                    "build it, or fix the path; it is relative to the file that sets it".into(),
                )),
            }
        }
        ParamKind::Through => Ok(Vec::new()),
    }
}

/// `bytes` kept in `blobs`, as the model names them.
fn blob(blobs: &mut Blobs, bytes: Vec<u8>) -> Value {
    let length = bytes.len();
    json!({ "sha256": blobs.add(bytes.into()).to_string(), "bytes": length })
}

/// Whether a text file param refuses `byte`, an ASCII control character but a tab, a line
/// feed or a carriage return.
fn not_text(byte: u8) -> bool {
    byte < 0x20 && !matches!(byte, b'\t' | b'\n' | b'\r')
}

/// A read that failed because no file is at the path, which is `firmware_missing`.
fn no_file(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::IsADirectory
    )
}

/// A file param's file that is there and did not read, such as one past the most a command
/// reads.
fn unread(rel: &str, error: &std::io::Error) -> (Code, String, String) {
    let hint = if error.kind() == std::io::ErrorKind::FileTooLarge {
        "the files of a real project come to a few MB; remove what is larger"
    } else {
        "check that the file is readable"
    };
    (
        Code::Io,
        format!("cannot read `{rel}`: {error}"),
        hint.into(),
    )
}

/// A MAC as the netlist writes it, six pairs of lowercase hex digits joined by `:`.
pub(crate) fn mac_text(mac: [u8; 6]) -> String {
    let pairs: Vec<String> = mac.iter().map(|byte| format!("{byte:02x}")).collect();
    pairs.join(":")
}

/// The MAC a scene gives a chip. It is the first 6 bytes of the SHA-256 of the chip's dotted
/// path in the scene, such as `board.mod.u1`, as a locally administered unicast address (bit 0
/// of the first byte clear, bit 1 set). Each chip in a scene has its own, the same on every run
/// and every machine.
pub(crate) fn derived_mac(path: &str) -> [u8; 6] {
    let digest = orbe_engine::blob::Sha256::of(path.as_bytes());
    let mut mac = [0; 6];
    mac.copy_from_slice(&digest.bytes()[..6]);
    mac[0] = mac[0] & !0b01 | 0b10;
    mac
}

/// How to fix a path a project reads from outside its folder.
pub(crate) const OUTSIDE_HINT: &str = "copy the file into the project's folder, such as build/, and write its path from the file that names it";

pub(crate) fn outside_message(rel: &str) -> String {
    format!("`{rel}` is outside the project's folder, and a project reads only its own files")
}

/// The bytes of `rel`, written in a file in `dir`, from the file inside `home` it names when
/// it is read. `None` when it leaves `home`: an absolute path, a `..` that steps out of `home`
/// at any point, or a link that leads out of it, checked on the file the bytes come from.
pub(crate) fn read_in_home(
    files: &Files,
    home: &Path,
    dir: &Path,
    rel: &str,
) -> Option<std::io::Result<Vec<u8>>> {
    let path = written_in_home(home, dir, rel)?;
    files.read_inside(&path, home).transpose()
}

/// `rel`, written in a file in `dir`, joined onto `home` with every `.` and `..` applied, or
/// `None` when it is absolute or a `..` steps out of `home`. Links are not followed.
pub(crate) fn written_in_home(home: &Path, dir: &Path, rel: &str) -> Option<PathBuf> {
    let written = Path::new(rel);
    if written.has_root() || written.is_absolute() {
        return None;
    }
    let mut names: Vec<&OsStr> = Vec::new();
    for component in dir
        .strip_prefix(home)
        .ok()?
        .components()
        .chain(written.components())
    {
        match component {
            Component::Normal(name) => names.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                names.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(
        names
            .iter()
            .fold(home.to_path_buf(), |path, name| path.join(name)),
    )
}

/// The bytes of `rel` in the catalog copy of `id`. The path stays inside that part's folder.
fn catalog_bytes(files: &Files, id: &str, rel: &str) -> Option<Vec<u8>> {
    let rel = catalog_rel(rel)?;
    files.catalog().file(id, &rel).map(<[u8]>::to_vec)
}

/// `rel` as a catalog key: `.` dropped, `/` between names, and no step that leaves the folder.
pub(crate) fn catalog_rel(rel: &str) -> Option<String> {
    if Path::new(rel).is_absolute() {
        return None;
    }
    let mut names = Vec::new();
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(name) => names.push(name.to_str()?),
            Component::CurDir => {}
            Component::ParentDir => {
                names.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if names.is_empty() {
        return None;
    }
    Some(names.join("/"))
}

pub(crate) fn number(
    unit: Unit,
    range: Range,
    node: &Node,
) -> Result<Value, (Code, String, String)> {
    if unit == Unit::Date {
        return date(node);
    }
    let example = || {
        format!(
            "write a number and an optional prefix, such as {}",
            unit.example()
        )
    };
    if node.props().is_some() {
        return value_object(unit, range, node);
    }
    let text = match (node.str(), node.number()) {
        (Some(text), _) => text.to_string(),
        (None, Some(_)) => node.raw_number().unwrap_or("").to_string(),
        _ => {
            return Err(fail(
                format!(
                    "expected a number in {}, such as {}",
                    unit.as_str(),
                    unit.example()
                ),
                example(),
            ));
        }
    };
    let shift = if unit == Unit::Second { 12 } else { 0 };
    let value = units::parse(&text, unit, shift).map_err(|reason| {
        fail(
            format!(
                "{reason}; expected a number in {}, such as {}",
                unit.as_str(),
                unit.example()
            ),
            example(),
        )
    })?;
    bounded(unit, range, &text, value)
}

/// The value of a [`Unit::Date`] param. The registers of a clock chip hold the years 2000 to 2099.
fn date(node: &Node) -> Result<Value, (Code, String, String)> {
    let seconds = node.str().and_then(crate::network::civil_seconds);
    match seconds {
        Some(seconds) if (YEAR_2000_S..YEAR_2100_S).contains(&seconds) => {
            Ok(json!({ "value": seconds, "unit": "s" }))
        }
        _ => {
            let written = node
                .str()
                .map_or_else(|| node.what().to_string(), |text| format!("`{text}`"));
            Err(fail(
                format!("{written} is not a date and time from 2000 to 2099"),
                format!(
                    "write the date, `T` and the time, such as {}, with no `Z` or zone, since a clock chip knows none",
                    Unit::Date.example()
                ),
            ))
        }
    }
}

/// 2000-01-01 and 2100-01-01, in seconds from 1970-01-01.
const YEAR_2000_S: u64 = 946_684_800;
const YEAR_2100_S: u64 = 4_102_444_800;

fn value_object(unit: Unit, range: Range, node: &Node) -> Result<Value, (Code, String, String)> {
    let shape = "a value object is { \"value\", \"unit\", \"source\" }";
    let shape_hint = format!(
        "write value, unit and source, or a string such as {}",
        unit.example()
    );
    let Some(props) = node.props() else {
        return Err(fail(shape, shape_hint));
    };
    let keys_ok = props.len() == 3
        && props
            .iter()
            .all(|p| matches!(p.key.as_str(), "value" | "unit" | "source"));
    if !keys_ok {
        return Err(fail(shape, shape_hint));
    }
    let (Some(value_node), Some(unit_text), Some(source)) = (
        node.get("value"),
        node.get("unit").and_then(Node::str),
        node.get("source"),
    ) else {
        return Err(fail(shape, shape_hint));
    };
    if !source_ok(source) {
        let shown = source
            .raw_number()
            .or_else(|| source.str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| source.what().to_string());
        return Err(fail(
            format!("source `{shown}` is not a source"),
            "source is \"user\", { \"closed_form\": { \"note\" } }, { \"estimate\": { \"note\" } }, or { \"datasheet\": { \"doc\", \"at\", \"basis\" } }",
        ));
    }
    let Some(number) = value_node.number() else {
        return Err(fail(shape, shape_hint));
    };
    let shown = value_node.raw_number().unwrap_or("");
    if !number.is_finite() {
        return Err(fail(
            format!("{shown} is not a finite number"),
            format!("write a finite number, such as {}", unit.example()),
        ));
    }
    if unit == Unit::Second {
        if unit_text != "ps" {
            return Err(fail(
                format!(
                    "the unit is `{unit_text}`, and a duration in the netlist is an integer number of picoseconds"
                ),
                "write \"1ms\", or a value object with \"unit\": \"ps\"",
            ));
        }
        in_range(range, unit, shown, number / 1e12)?;
        return Ok(json!({ "value": number, "unit": "ps" }));
    }
    if unit_text != unit.as_str() {
        return Err(fail(
            format!(
                "the unit is `{unit_text}`, and this param is in {}",
                unit.as_str()
            ),
            format!(
                "use the unit {}, or a string such as {}",
                unit.as_str(),
                unit.example()
            ),
        ));
    }
    in_range(range, unit, shown, number)?;
    Ok(json!({ "value": number, "unit": unit_text }))
}

fn bounded(
    unit: Unit,
    range: Range,
    text: &str,
    value: f64,
) -> Result<Value, (Code, String, String)> {
    if unit == Unit::Second && value < 0.0 {
        return Err(fail(
            format!("{text} is negative"),
            "write a positive duration, such as \"1ms\"",
        ));
    }
    let (si, unit_text) = if unit == Unit::Second {
        (value / 1e12, "ps")
    } else {
        (value, unit.as_str())
    };
    in_range(range, unit, text, si)?;
    Ok(json!({ "value": value, "unit": unit_text }))
}

/// Whether `value` sits on a `step` grid anchored at `anchor` (`anchor + k * step` for an
/// integer `k`), allowing for IEEE-754 decimal rounding.
pub fn on_step(value: f64, anchor: f64, step: f64) -> bool {
    if !value.is_finite() || !anchor.is_finite() || !step.is_finite() || step <= 0.0 {
        return false;
    }
    let steps = (value - anchor) / step;
    if !steps.is_finite() {
        return false;
    }
    let nearest = libm::round(steps);
    let tol = (1e-9 * libm::fabs(nearest).max(1.0)).min(1e-4);
    libm::fabs(steps - nearest) <= tol
}

fn in_range(range: Range, unit: Unit, text: &str, si: f64) -> Result<(), (Code, String, String)> {
    if !inside(range, si) {
        let bounds = bounds(range, unit);
        return Err(fail(
            format!("{text} is out of range; it must be {bounds}"),
            format!("write a value {bounds}"),
        ));
    }
    if let Some(step) = range.step {
        let anchor = range.lower().unwrap_or(0.0);
        if !on_step(si, anchor, step) {
            let amount = |value: f64| match unit {
                Unit::One => value.to_string(),
                unit => format!("{value} {}", unit.as_str()),
            };
            let step_text = amount(step);
            let from = match range.lower() {
                Some(lower) => format!(" from {}", amount(lower)),
                None => String::new(),
            };
            return Err(fail(
                format!("{text} is not a step of {step_text}{from}"),
                format!("write a multiple of {step_text}{from}"),
            ));
        }
    }
    Ok(())
}

/// The test [`number`] puts a value through, in SI units.
fn inside(range: Range, si: f64) -> bool {
    range.min.is_none_or(|min| si >= min)
        && range.max.is_none_or(|max| si <= max)
        && range.above.is_none_or(|above| si > above)
        && range.below.is_none_or(|below| si < below)
}

/// The bounds as a value must meet them, such as `greater than 0 ohm and less than 5 ohm`.
fn bounds(range: Range, unit: Unit) -> String {
    let amount = |bound: f64| match unit {
        Unit::One => bound.to_string(),
        unit => format!("{bound} {}", unit.as_str()),
    };
    [
        range.min.map(|min| format!("at least {}", amount(min))),
        range
            .above
            .map(|above| format!("greater than {}", amount(above))),
        range.max.map(|max| format!("at most {}", amount(max))),
        range
            .below
            .map(|below| format!("less than {}", amount(below))),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" and ")
}

pub(crate) fn source_ok(node: &Node) -> bool {
    if let Some(text) = node.str() {
        return text == "user";
    }
    let Some(props) = node.props() else {
        return false;
    };
    if props.len() != 1 {
        return false;
    }
    match props[0].key.as_str() {
        "closed_form" | "estimate" => props[0].value.props().is_some_and(|fields| {
            fields.len() == 1 && fields[0].key == "note" && fields[0].value.str().is_some()
        }),
        "datasheet" => props[0].value.props().is_some_and(|fields| {
            fields.len() == 3
                && fields
                    .iter()
                    .any(|f| f.key == "doc" && f.value.str().is_some())
                && fields
                    .iter()
                    .any(|f| f.key == "at" && f.value.str().is_some())
                && fields.iter().any(|f| {
                    f.key == "basis"
                        && matches!(
                            f.value.str(),
                            Some("typical" | "min" | "max" | "nominal" | "absolute_max")
                        )
                })
        }),
        _ => false,
    }
}

/// The tokens of a pointer into a model, such as `/bounce/window`. Each token is a field name.
/// An empty one, as in `/`, `//x` or `/a/`, names no field.
pub(crate) fn tokens(pointer: &str) -> Result<Vec<&str>, String> {
    let Some(rest) = pointer.strip_prefix('/') else {
        return Err(format!(
            "`{pointer}` is not a pointer into `model`; it starts with /"
        ));
    };
    let tokens: Vec<&str> = rest.split('/').collect();
    if tokens.iter().any(|token| token.is_empty()) {
        return Err(format!(
            "`{pointer}` is not a pointer into `model`; a pointer names a model field, and this name is empty"
        ));
    }
    Ok(tokens)
}

/// The pointer made of `tokens`, such as `/bounce`.
pub(crate) fn pointer_of(tokens: &[&str]) -> String {
    tokens.iter().map(|t| format!("/{t}")).collect()
}

/// `pointer` as a dotted field for a message, such as `bounce.window`.
pub(crate) fn dotted(pointer: &str) -> String {
    pointer.trim_start_matches('/').replace('/', ".")
}

/// Whether `pointer` is `outer` or lies inside it.
pub(crate) fn within(pointer: &str, outer: &str) -> bool {
    pointer == outer
        || pointer
            .strip_prefix(outer)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// What one pointer token finds in a value.
pub(crate) enum Step<'v> {
    Found(&'v Value),
    Missing,
    /// An index at or past the end of a list of this many items.
    PastEnd(usize),
    /// A token that is not an index, into a list.
    NotIndex,
    /// The value holds no fields: a number, a string, a boolean or null.
    Leaf,
}

pub(crate) fn step<'v>(node: &'v Value, token: &str) -> Step<'v> {
    match node {
        Value::Object(map) => map.get(token).map_or(Step::Missing, Step::Found),
        Value::Array(items) => match index(token) {
            Some(i) if i < items.len() => Step::Found(&items[i]),
            Some(_) => Step::PastEnd(items.len()),
            None => Step::NotIndex,
        },
        _ => Step::Leaf,
    }
}

/// What a write's `value` holds at `rest`, a pointer inside it.
pub(crate) enum Cover {
    /// It leaves the field out.
    Gap,
    /// It writes the field, or a value with no fields on its way.
    Value,
    /// It writes an object on the way null.
    Off,
}

pub(crate) fn cover(value: &Value, rest: &str) -> Cover {
    let mut node = value;
    for token in rest.split('/').skip(1) {
        match step(node, token) {
            Step::Found(next) => node = next,
            Step::Missing => return Cover::Gap,
            Step::Leaf if node.is_null() => return Cover::Off,
            Step::Leaf | Step::PastEnd(_) | Step::NotIndex => return Cover::Value,
        }
    }
    Cover::Value
}

fn index(token: &str) -> Option<usize> {
    let plain = token == "0" || (!token.starts_with('0') && !token.starts_with('+'));
    token.parse().ok().filter(|_| plain)
}

fn step_mut<'v>(node: &'v mut Value, token: &str) -> Option<&'v mut Value> {
    match node {
        Value::Object(map) => map.get_mut(token),
        Value::Array(items) => index(token).and_then(|i| items.get_mut(i)),
        _ => None,
    }
}

/// The first object on the way to `pointer`'s field that `model` writes null, such as `/bounce`
/// for `/bounce/window`.
pub(crate) fn first_null(model: &Value, pointer: &str) -> Option<String> {
    let (at, found) = blocked(model, pointer)?;
    let written = found.is_none() && model.pointer(&at).is_some_and(Value::is_null);
    written.then_some(at)
}

/// Where the way to `pointer`'s field stops in `model`: the pointer of the first value on it
/// that is null, missing, or holds no fields, with that value when it is one. `None` when the
/// field's object or list is there.
pub(crate) fn blocked<'v>(model: &'v Value, pointer: &str) -> Option<(String, Option<&'v Value>)> {
    let tokens = tokens(pointer).ok()?;
    let mut node = model;
    for (i, token) in tokens[..tokens.len() - 1].iter().enumerate() {
        let at = pointer_of(&tokens[..=i]);
        match step(node, token) {
            Step::Found(next) if next.is_object() || next.is_array() => node = next,
            Step::Found(Value::Null) | Step::Missing | Step::PastEnd(_) | Step::NotIndex => {
                return Some((at, None));
            }
            Step::Found(leaf) => return Some((at, Some(leaf))),
            Step::Leaf => return Some((pointer_of(&tokens[..i]), Some(node))),
        }
    }
    let last = tokens[tokens.len() - 1];
    match (node, step(node, last)) {
        (Value::Object(_), _) | (_, Step::Found(_)) => None,
        _ => Some((pointer_of(&tokens[..tokens.len() - 1]), Some(node))),
    }
}

/// Puts `value` at a JSON pointer, merging two objects. A list item is one that is there. An
/// object on the way that is null or missing is made only when `create` is set. Returns
/// whether the value was written.
pub(crate) fn set(target: &mut Value, pointer: &str, value: Value, create: bool) -> bool {
    let Ok(tokens) = tokens(pointer) else {
        return false;
    };
    let (last, through) = tokens.split_last().expect("split yields one token");
    let mut node = target;
    for token in through {
        if create
            && let Value::Object(map) = node
            && map.get(*token).is_none_or(Value::is_null)
        {
            map.insert((*token).to_string(), Value::Object(Map::new()));
        }
        match step_mut(node, token) {
            Some(next) if next.is_object() || next.is_array() => node = next,
            _ => return false,
        }
    }
    let slot = match node {
        Value::Object(map) => map.entry((*last).to_string()).or_insert(Value::Null),
        node => match step_mut(node, last) {
            Some(slot) => slot,
            None => return false,
        },
    };
    match (slot, value) {
        (Value::Object(existing), Value::Object(new)) => existing.extend(new),
        (slot, value) => *slot = value,
    }
    true
}
