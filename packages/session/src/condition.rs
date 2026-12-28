//! The one condition grammar `expect` and `step --until` share.

use std::fmt;

use orbe_scene::word;
use serde::{Deserialize, Serialize};

use crate::target::Ref;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Condition {
    /// `@led1 lit`, `@nano.D13 high`.
    State(Ref, State),
    /// `@led1.i > 5mA`.
    Compare(Ref, Op, Amount),
    /// `@pixel rgb(255,0,0)`: every LED of an addressable part shows that colour.
    Color(Ref, Rgb),
    /// `@oled.display.screen shows tests/hello.screen`: the screen shows the rows the file
    /// holds, by its path from the scene's folder. A file named `.rgb565` holds each pixel of the
    /// glass instead.
    /// `shows one of a.screen b.screen` holds when any of its files fits.
    Shows(Ref, Vec<String>),
    /// `@lcd.display.screen pixel 30 30 rgb(255,0,0)`: the glass pixel at column 30, row 30
    /// shows that colour.
    Pixel(Ref, u16, u16, Rgb),
    /// `@lcd.text contains "Hello"`: the visible LCD text contains `Needle`.
    TextContains(Ref, Needle),
    /// `@sd.card file log.csv contains "3,9"`: the file on the SD card contains `Needle`.
    CardFile(Ref, String, Needle),
    /// `@lcd.text line 0 "Hello"`: visible LCD line `0` or `1` matches (trailing spaces trimmed).
    TextLine(Ref, u8, String),
    /// `@lcd.text blank`: every visible LCD line is blank.
    TextBlank(Ref),
    /// `@disp.digit 8`, or `@disp.digit blank` when no segment a–g is lit.
    Digit(Ref, String),
    /// `serial contains "pressed"`: the text one port sent contains it. `@left.serial contains
    /// "pressed"` reads the ports of that part alone.
    SerialContains(Option<Ref>, Needle),
    /// `serial not contains "error"`: no port's text so far contains it.
    SerialLacks(Option<Ref>, Needle),
    /// `warning rating.voltage @lcd.VCC`: that code fired on that pin, part or quantity. A code
    /// that checks several rules names one, as `warning chip.protocol init_wait @lcd.display`.
    Warning {
        code: String,
        /// `None` for a code with no rules, or when the line leaves out the one it needs, which
        /// the live session refuses with the rules that fired.
        rule: Option<String>,
        on: Ref,
    },
    /// `no diagnostics`.
    NoDiagnostics,
    /// `@board.wifi connected`, or `disconnected`.
    Wifi(Ref, bool),
    /// `@board.wifi.ip 192.168.1.100`.
    WifiIp(Ref, String),
    /// `network contains "board joined home"`: a line of the network's log contains it.
    NetworkContains(Needle),
    /// `network not contains "published"`: no line of the network's log contains it.
    NetworkLacks(Needle),
    /// `network.http.count >= 2`.
    HttpCount(Op, u64),
    /// `network.http.last.body contains "temp"`.
    HttpBodyContains(Needle),
    /// `network.mqtt "state/relay" "on"`: the latest payload on the topic is that text, or
    /// contains it when `contains` is set.
    Mqtt {
        topic: String,
        want: String,
        contains: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Lit,
    Dim,
    Off,
    Closed,
    Open,
    High,
    Low,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Lit => "lit",
            State::Dim => "dim",
            State::Off => "off",
            State::Closed => "closed",
            State::Open => "open",
            State::High => "high",
            State::Low => "low",
        }
    }

    /// The light state, for a part that states `lit` and `dim`.
    pub fn light(self) -> Option<crate::reply::Light> {
        match self {
            State::Lit => Some(crate::reply::Light::Lit),
            State::Dim => Some(crate::reply::Light::Dim),
            State::Off => Some(crate::reply::Light::Off),
            State::Closed | State::Open | State::High | State::Low => None,
        }
    }

    fn parse(word: &str) -> Option<State> {
        [
            State::Lit,
            State::Dim,
            State::Off,
            State::Closed,
            State::Open,
            State::High,
            State::Low,
        ]
        .into_iter()
        .find(|s| s.as_str() == word)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    Lt,
    Le,
    Gt,
    Ge,
}

impl Op {
    pub fn as_str(self) -> &'static str {
        match self {
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
        }
    }

    pub fn holds(self, left: f64, right: f64) -> bool {
        match self {
            Op::Lt => left < right,
            Op::Le => left <= right,
            Op::Gt => left > right,
            Op::Ge => left >= right,
        }
    }

    fn parse(word: &str) -> Option<Op> {
        [Op::Lt, Op::Le, Op::Gt, Op::Ge]
            .into_iter()
            .find(|o| o.as_str() == word)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unit {
    Ampere,
    Volt,
    Watt,
    Hertz,
    /// A shaft angle, as `90deg`.
    Degree,
    /// A shaft speed in revolutions per minute, as `3000rpm`.
    Rpm,
}

impl Unit {
    pub fn as_str(self) -> &'static str {
        match self {
            Unit::Ampere => "A",
            Unit::Volt => "V",
            Unit::Watt => "W",
            Unit::Hertz => "Hz",
            Unit::Degree => "deg",
            Unit::Rpm => "rpm",
        }
    }

    pub fn parse(text: &str) -> Option<Unit> {
        [
            Unit::Ampere,
            Unit::Volt,
            Unit::Watt,
            Unit::Hertz,
            Unit::Degree,
            Unit::Rpm,
        ]
        .into_iter()
        .find(|u| u.as_str() == text)
    }
}

/// A colour as `rgb(` red, green and blue `)`, each 0 to 255, such as `rgb(255,128,0)`. A word
/// that starts with `#` is a comment on a command line, so a colour is not written in hex. Its
/// wire form is that text without spaces, read by `parse`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Rgb(pub [u8; 3]);

impl Rgb {
    /// `rgb(255,0,0)`, with or without spaces after the commas.
    pub fn parse(text: &str) -> Result<Rgb, String> {
        let bad = || {
            format!(
                "`{text}` is not a colour; write red, green and blue from 0 to 255, such as `rgb(255,0,0)`"
            )
        };
        let inner = text
            .strip_prefix("rgb(")
            .and_then(|rest| rest.strip_suffix(')'))
            .ok_or_else(bad)?;
        let channels: Vec<u8> = inner
            .split(',')
            .map(|channel| channel.trim().parse::<u8>().map_err(|_| bad()))
            .collect::<Result<_, _>>()?;
        let [r, g, b] = channels[..] else {
            return Err(bad());
        };
        Ok(Rgb([r, g, b]))
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [r, g, b] = self.0;
        write!(f, "rgb({r},{g},{b})")
    }
}

impl TryFrom<String> for Rgb {
    type Error = String;

    fn try_from(text: String) -> Result<Rgb, String> {
        Rgb::parse(&text)
    }
}

impl From<Rgb> for String {
    fn from(rgb: Rgb) -> String {
        rgb.to_string()
    }
}

/// The text `serial contains` looks for. It is never empty, because `""` is in any serial.
/// Its wire form is the text, read by `parse`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Needle(String);

impl Needle {
    pub fn parse(text: &str) -> Result<Needle, String> {
        if text.is_empty() {
            return Err("`contains` needs text, because `\"\"` is in any text".to_string());
        }
        Ok(Needle(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Needle {
    type Error = String;

    fn try_from(text: String) -> Result<Needle, String> {
        Needle::parse(&text)
    }
}

impl From<Needle> for String {
    fn from(needle: Needle) -> String {
        needle.0
    }
}

/// A value in its SI unit, as written: `5mA` is 0.005 A, and `3.2e-7A` is 320 nA.
/// Its wire form is the text as written, read by `parse`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Amount {
    pub value: f64,
    pub unit: Unit,
    pub written: String,
}

impl TryFrom<String> for Amount {
    type Error = String;

    fn try_from(text: String) -> Result<Amount, String> {
        Amount::parse(&text)
    }
}

impl From<Amount> for String {
    fn from(amount: Amount) -> String {
        amount.written
    }
}

const PREFIXES: &[(&str, f64)] = &[
    ("p", 1e-12),
    ("n", 1e-9),
    ("u", 1e-6),
    ("µ", 1e-6),
    ("m", 1e-3),
    ("k", 1e3),
    ("M", 1e6),
];

impl Amount {
    pub fn parse(text: &str) -> Result<Amount, String> {
        let bad = || format!("`{text}` is not a value with a unit, such as `5mA` or `2.5V`");
        let split = text
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
            .ok_or_else(bad)?;
        let (number, suffix) = text.split_at(split);
        let number: f64 = number
            .parse()
            .ok()
            .filter(|n: &f64| n.is_finite())
            .ok_or_else(bad)?;
        let (scale, unit) = match Unit::parse(suffix) {
            Some(unit) => (1.0, unit),
            None => PREFIXES
                .iter()
                .find_map(|(p, scale)| Some((*scale, Unit::parse(suffix.strip_prefix(p)?)?)))
                .ok_or_else(bad)?,
        };
        Ok(Amount {
            value: number * scale,
            unit,
            written: text.to_string(),
        })
    }
}

fn digit_word(word: &str) -> bool {
    word == "blank" || (word.len() == 1 && word.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `r` is a ref whose last name is `last`, one of [`orbe_scene::word`]'s, which name
/// nothing else below a part.
fn ends_in(r: &str, last: &str) -> bool {
    r.starts_with('@') && r.strip_suffix(last).is_some_and(|part| part.ends_with('.'))
}

/// Whether `r` names what a part sent, such as `@left.serial`.
pub(crate) fn names_serial(r: &str) -> bool {
    ends_in(r, word::SERIAL)
}

/// The path `file`, spelled one way. One that leaves the project stays, for its read to refuse.
fn one_spelling(file: &str) -> String {
    orbe_scene::project_path(file).unwrap_or_else(|| file.to_string())
}

impl Condition {
    /// The ref it reads, when it reads one.
    pub fn target(&self) -> Option<&Ref> {
        match self {
            Condition::State(r, _)
            | Condition::Compare(r, ..)
            | Condition::Color(r, _)
            | Condition::Shows(r, _)
            | Condition::Pixel(r, ..)
            | Condition::TextContains(r, _)
            | Condition::CardFile(r, ..)
            | Condition::TextLine(r, ..)
            | Condition::TextBlank(r)
            | Condition::Digit(r, _)
            | Condition::Wifi(r, _)
            | Condition::WifiIp(r, _)
            | Condition::SerialContains(Some(r), _)
            | Condition::SerialLacks(Some(r), _)
            | Condition::Warning { on: r, .. } => Some(r),
            Condition::SerialContains(None, _)
            | Condition::SerialLacks(None, _)
            | Condition::NoDiagnostics
            | Condition::NetworkContains(_)
            | Condition::NetworkLacks(_)
            | Condition::HttpCount(..)
            | Condition::HttpBodyContains(_)
            | Condition::Mqtt { .. } => None,
        }
    }

    /// Parses the words after `expect` or `step --until`.
    pub fn parse(words: &[String]) -> Result<Condition, String> {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["no", "diagnostics"] => Ok(Condition::NoDiagnostics),
            ["diagnostics", "contains", ..] => Err(
                "a warning is matched by its code and pin, not its text, such as `warning rating.voltage @lcd.VCC`".to_string(),
            ),
            ["warning", code, rule @ .., r] if r.starts_with('@') && rule.len() <= 1 => {
                if orbe_engine::diagnostic::Group::of(code).is_none() {
                    return Err(format!(
                        "`{code}` is not a warning code; a warning prints its code in brackets, such as `warning[rating.voltage]`"
                    ));
                }
                let on = Ref::parse(r)?;
                let rules = orbe_engine::diagnostic::rules(code);
                let rule = rule.first().map(|rule| (*rule).to_string());
                if let Some(rule) = &rule {
                    if rules.is_empty() {
                        return Err(format!(
                            "`{code}` takes no rule; write `warning {code} {r}`"
                        ));
                    }
                    if !rules.contains(&rule.as_str()) {
                        return Err(format!(
                            "`{rule}` is not a rule of `{code}`; {}its rules are {}",
                            orbe_scene::did_you_mean(rule, rules.iter().copied(), ""),
                            rules.join(", ")
                        ));
                    }
                }
                Ok(Condition::Warning {
                    code: (*code).to_string(),
                    rule,
                    on,
                })
            }
            ["warning", ..] => Err(
                "`warning` needs a code and a pin, part or quantity, such as `warning rating.voltage @lcd.VCC`".to_string(),
            ),
            [word::SERIAL, "contains", text] => {
                Ok(Condition::SerialContains(None, Needle::parse(text)?))
            }
            [word::SERIAL, "not", "contains", text] => {
                Ok(Condition::SerialLacks(None, Needle::parse(text)?))
            }
            [r, "contains", text] if names_serial(r) => Ok(Condition::SerialContains(
                Some(Ref::parse(r)?),
                Needle::parse(text)?,
            )),
            [r, "not", "contains", text] if names_serial(r) => Ok(Condition::SerialLacks(
                Some(Ref::parse(r)?),
                Needle::parse(text)?,
            )),
            [word::NETWORK, "contains", text] => Ok(Condition::NetworkContains(Needle::parse(text)?)),
            [word::NETWORK, "not", "contains", text] => {
                Ok(Condition::NetworkLacks(Needle::parse(text)?))
            }
            ["network.http.count", op, count] => {
                let op = Op::parse(op)
                    .ok_or_else(|| format!("`{op}` is not a comparison; use <, <=, > or >="))?;
                let count = count
                    .parse()
                    .map_err(|_| format!("`{count}` is not a count; write a whole number"))?;
                Ok(Condition::HttpCount(op, count))
            }
            ["network.http.last.body", "contains", text] => {
                Ok(Condition::HttpBodyContains(Needle::parse(text)?))
            }
            ["network.mqtt", topic, "contains", text] => Ok(Condition::Mqtt {
                topic: (*topic).to_string(),
                want: Needle::parse(text)?.0,
                contains: true,
            }),
            ["network.mqtt", topic, payload] => Ok(Condition::Mqtt {
                topic: (*topic).to_string(),
                want: (*payload).to_string(),
                contains: false,
            }),
            [r, word @ ("connected" | "disconnected")] if r.starts_with('@') => {
                Ok(Condition::Wifi(Ref::parse(r)?, *word == "connected"))
            }
            [r, ip] if r.strip_suffix(".ip").is_some_and(|r| ends_in(r, word::WIFI)) => {
                Ok(Condition::WifiIp(Ref::parse(r)?, (*ip).to_string()))
            }
            [r, first, ..] if r.starts_with('@') && first.starts_with("rgb(") => {
                let colour = words[1..].concat();
                Ok(Condition::Color(Ref::parse(r)?, Rgb::parse(&colour)?))
            }
            [r, "pixel", x, y, first, ..] if r.starts_with('@') && first.starts_with("rgb(") => {
                let at = |word: &str| {
                    word.parse::<u16>().map_err(|_| {
                        format!("`{word}` is not a pixel; write its column and row from 0, such as `pixel 30 30 rgb(255,0,0)`")
                    })
                };
                let colour = words[4..].concat();
                Ok(Condition::Pixel(
                    Ref::parse(r)?,
                    at(x)?,
                    at(y)?,
                    Rgb::parse(&colour)?,
                ))
            }
            [r, "pixel", ..] if r.starts_with('@') => Err(format!(
                "`{}` names no pixel; write its column, row and colour, such as `{r} pixel 30 30 rgb(255,0,0)`",
                words.join(" ")
            )),
            [r, "shows", file] if r.starts_with('@') => {
                Ok(Condition::Shows(Ref::parse(r)?, vec![one_spelling(file)]))
            }
            [r, "shows", "one", "of", files @ ..] if r.starts_with('@') && !files.is_empty() => {
                let files = files.iter().map(|file| one_spelling(file)).collect();
                Ok(Condition::Shows(Ref::parse(r)?, files))
            }
            [r, "file", file, "contains", text] if r.starts_with('@') => Ok(Condition::CardFile(
                Ref::parse(r)?,
                (*file).to_string(),
                Needle::parse(text)?,
            )),
            [r, "file", ..] if r.starts_with('@') => Err(format!(
                "`{r} file` takes a file on the card and what it holds, such as `{r} file log.csv contains \"3,9\"`"
            )),
            [r, "contains", text] if r.starts_with('@') => Ok(Condition::TextContains(
                Ref::parse(r)?,
                Needle::parse(text)?,
            )),
            [r, "line", index, text] if r.starts_with('@') => {
                let row: u8 = index
                    .parse()
                    .map_err(|_| format!("`{index}` is not a line index; use 0 or 1"))?;
                if row > 1 {
                    return Err(format!("`{index}` is not a line index; use 0 or 1"));
                }
                Ok(Condition::TextLine(
                    Ref::parse(r)?,
                    row,
                    (*text).to_string(),
                ))
            }
            [r, "blank"] if r.starts_with('@') && !ends_in(r, word::DIGIT) => {
                Ok(Condition::TextBlank(Ref::parse(r)?))
            }
            [r, word] if ends_in(r, word::DIGIT) => {
                if !digit_word(word) {
                    return Err(format!(
                        "`{word}` is not a digit; use 0 to 9, or blank when no segment is lit"
                    ));
                }
                Ok(Condition::Digit(Ref::parse(r)?, (*word).to_string()))
            }
            [r, word] if r.starts_with('@') => {
                let state = State::parse(word).ok_or_else(|| {
                    format!("`{word}` is not a state; use lit, dim, off, closed, open, high, low or a colour such as rgb(255,0,0)")
                })?;
                Ok(Condition::State(Ref::parse(r)?, state))
            }
            [r, op, value] if r.starts_with('@') => {
                let op = Op::parse(op)
                    .ok_or_else(|| format!("`{op}` is not a comparison; use <, <=, > or >="))?;
                Ok(Condition::Compare(
                    Ref::parse(r)?,
                    op,
                    Amount::parse(value)?,
                ))
            }
            [r] if r.starts_with('@') => Err(format!(
                "`{r}` needs what to expect of it, such as `{r} lit` or `{r} rgb(255,0,0)`; a word that starts with # is a comment"
            )),
            [] => Err("a condition is missing".to_string()),
            _ => Err(format!(
                "`{}` is not a condition; write `@led1 lit`, `@led1.brightness > 2mA`, `@pixel rgb(255,0,0)`, `serial contains \"text\"`, `warning rating.voltage @lcd.VCC` or `no diagnostics`",
                words.join(" ")
            )),
        }
    }
}

impl fmt::Display for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Condition::State(r, state) => write!(f, "{r} {}", state.as_str()),
            Condition::Compare(r, op, amount) => {
                write!(f, "{r} {} {}", op.as_str(), amount.written)
            }
            Condition::Color(r, rgb) => write!(f, "{r} {rgb}"),
            Condition::Shows(r, files) => match &files[..] {
                [file] => write!(f, "{r} shows {file}"),
                _ => write!(f, "{r} shows one of {}", files.join(" ")),
            },
            Condition::Pixel(r, x, y, rgb) => write!(f, "{r} pixel {x} {y} {rgb}"),
            Condition::TextContains(r, text) => write!(f, "{r} contains {:?}", text.as_str()),
            Condition::CardFile(r, file, text) => {
                let text = text.as_str();
                if file.contains([' ', '"', '\'', '#']) {
                    write!(f, "{r} file {file:?} contains {text:?}")
                } else {
                    write!(f, "{r} file {file} contains {text:?}")
                }
            }
            Condition::TextLine(r, row, text) => write!(f, "{r} line {row} {text:?}"),
            Condition::TextBlank(r) => write!(f, "{r} blank"),
            Condition::Digit(r, digit) => write!(f, "{r} {digit}"),
            Condition::SerialContains(Some(r), text) => {
                write!(f, "{r} contains {:?}", text.as_str())
            }
            Condition::SerialContains(None, text) => {
                write!(f, "serial contains {:?}", text.as_str())
            }
            Condition::SerialLacks(Some(r), text) => {
                write!(f, "{r} not contains {:?}", text.as_str())
            }
            Condition::SerialLacks(None, text) => {
                write!(f, "serial not contains {:?}", text.as_str())
            }
            Condition::Warning { code, rule, on } => match rule {
                Some(rule) => write!(f, "warning {code} {rule} {on}"),
                None => write!(f, "warning {code} {on}"),
            },
            Condition::NoDiagnostics => f.write_str("no diagnostics"),
            Condition::Wifi(r, true) => write!(f, "{r} connected"),
            Condition::Wifi(r, false) => write!(f, "{r} disconnected"),
            Condition::WifiIp(r, ip) => write!(f, "{r} {ip}"),
            Condition::NetworkContains(text) => {
                write!(f, "network contains {:?}", text.as_str())
            }
            Condition::NetworkLacks(text) => {
                write!(f, "network not contains {:?}", text.as_str())
            }
            Condition::HttpCount(op, count) => {
                write!(f, "network.http.count {} {count}", op.as_str())
            }
            Condition::HttpBodyContains(text) => {
                write!(f, "network.http.last.body contains {:?}", text.as_str())
            }
            Condition::Mqtt {
                topic,
                want,
                contains: false,
            } => write!(f, "network.mqtt {topic:?} {want:?}"),
            Condition::Mqtt {
                topic,
                want,
                contains: true,
            } => write!(f, "network.mqtt {topic:?} contains {want:?}"),
        }
    }
}
