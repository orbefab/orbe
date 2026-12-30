//! The live command table. Each command is one typed entry, parsed from the words a person or
//! a test file writes.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use orbe_engine::world::Quantity;
use orbe_scene::word;

use crate::condition::{Condition, names_serial};
use crate::duration::Duration;
use crate::target::Ref;

/// A command's wire form, for a session process and its client, is its serde form.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    Open(PathBuf),
    Close,
    Press(Ref),
    /// A finger down on a touch controller at a point, or moved there while down, such as
    /// `press @tp 180 90`.
    Touch(Touch),
    /// Opens a switch, or lifts the finger off a touch controller.
    Release(Ref),
    Set(WorldSet),
    /// A part's live param, such as `set @pot1.position 0.8`.
    SetParam(ParamSet),
    Get(Ref),
    /// `get <ref> --out <file>` of a screen or an SD card: `Get`, with each pixel or each file's
    /// bytes, so the client can write them.
    GetPixels(Ref),
    /// `get @sd.card log.csv`: one file on an SD card, by its path there.
    GetFile {
        target: Ref,
        file: String,
    },
    /// `get serial`: the text the session keeps of each serial port, or of the ports of one
    /// part, as `get @left.serial` asks.
    GetSerial(Option<Ref>),
    /// A world quantity the scene declares, such as `light`, read by `get light` or `get @world.light`.
    GetWorld(Quantity),
    /// `get network`, or a path below it such as `network.http.count`. `topic` is the topic
    /// `get network.mqtt "<topic>"` or `get network.mqtt.retained "<topic>"` names.
    GetNetwork {
        path: String,
        topic: Option<String>,
    },
    /// `set network.aps.<name>.up false` or `set network.aps.<name>.rssi -80`.
    SetNetwork {
        path: String,
        value: String,
    },
    /// `set network.mqtt.publish <topic> <payload>`: the broker publishes it now.
    /// `set network.mqtt.retain <topic> <payload>` sets the retain flag, so the payload is also
    /// the one each later subscriber is given.
    Publish {
        topic: String,
        payload: String,
        #[serde(default)]
        retain: bool,
    },
    Step(Step),
    Play,
    Pause,
    Snapshot,
    Expect(Condition),
}

/// A finger at `(x, y)` on the touch controller `target`, in the controller's own coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Touch {
    pub target: Ref,
    pub x: u16,
    pub y: u16,
}

/// A world quantity's new value, in its unit, inside its range.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldSet {
    pub quantity: Quantity,
    pub value: f64,
}

/// A part's param, named as `@pot1.position`, and the text written for its value. The open
/// scene reads that text in the param's unit, with the same grammar a scene uses, after it
/// knows whether the param can change while the session runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamSet {
    pub target: Ref,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Step {
    For(Duration),
    Until {
        condition: Condition,
        timeout: Duration,
    },
}

/// `step --until` gives up after 10 s of simulated time unless `--timeout` says otherwise.
pub const UNTIL_TIMEOUT: Duration = Duration::from_ms(10_000);

/// One row of the table: the name, the usage line, what it does, and its parser. `root` is
/// the project folder relative paths start from.
pub struct Spec {
    pub name: &'static str,
    pub usage: &'static str,
    pub about: &'static str,
    parse: fn(&[String], &Path) -> Result<Command, String>,
}

pub const COMMANDS: &[Spec] = &[
    Spec {
        name: "open",
        usage: "open [<scene>]",
        about: "Checks the scene and opens it at t = 0, paused. The scene is scene.jsonc by default.",
        parse: |args, root| match args {
            [] => Ok(Command::Open(root.join("scene.jsonc"))),
            [dashes, scene] if dashes == "--" => Ok(Command::Open(root.join(scene))),
            [flag] if flag.starts_with('-') => Err(format!(
                "`{flag}` is a flag, not a scene; write a scene named so as `./{flag}`"
            )),
            [scene] => Ok(Command::Open(root.join(scene))),
            _ => Err("takes at most one scene".into()),
        },
    },
    Spec {
        name: "close",
        usage: "close",
        about: "Ends the session.",
        parse: |args, _| none(args, Command::Close),
    },
    Spec {
        name: "press",
        usage: "press <ref> [<x> <y>]",
        about: "Closes a switch, named by its part, such as @btn1. On a touch controller, puts a finger down at a point in the controller's coordinates, such as `press @tp 180 90`. A press while the finger is down moves it there.",
        parse: |args, _| parse_press(args),
    },
    Spec {
        name: "release",
        usage: "release <ref>",
        about: "Opens a switch, named by its part, such as @btn1, or lifts the finger off a touch controller.",
        parse: |args, _| one_ref(args).map(Command::Release),
    },
    Spec {
        name: "set",
        usage: "set <quantity> <value> | set <ref> <value> | set network.<path> <value> | set network.mqtt.publish <topic> <payload> | set network.mqtt.retain <topic> <payload>",
        about: "Sets a world quantity the scene declares, from now on: temperature in degC, humidity in %RH, light in lx or pressure in Pa, such as `set light 50`. Or turns a part's live param, such as a potentiometer's position, as in `set @pot1.position 0.8`. `set @sd.card out` pulls an SD card and `in` puts it back. A param takes the same quantity text a scene does, such as `9V` or `10k`. Or takes the access point down or up, or sets its signal, as in `set network.aps.home.up false`, or has the broker publish, as in `set network.mqtt.publish cmd/relay on`. `network.mqtt.retain` publishes with the retain flag, so the payload also replaces the retained one each new subscriber is given, and an empty payload clears it.",
        parse: |args, _| parse_set(args),
    },
    Spec {
        name: "get",
        usage: "get | get <ref> | get <quantity> | get serial | get <ref>.serial | get <card> <file> | get network[.<path>] | get network.mqtt <topic> | get network.mqtt.retained <topic>",
        about: "Shows each part's state, serial and diagnostics now. Or reads one part, pin or quantity, the text each serial port sent, one board's own as `@left.serial`, or the network, such as `get network.http.last.body`. `network.mqtt <topic>` is the topic's last payload, and `network.mqtt.retained <topic>` is the one each new subscriber is given. A screen prints a summary. An SD card lists its files, and `get @sd.card log.csv` prints one. `--out saved/` writes them all into a folder, and with a file named that one, and neither writes over a file that is there. For a screen `--out <file>` writes it as PNG, `.screen` or `.rgb565` by the file's name, or writes the serial text, and `--art` prints a screen as text.",
        parse: |args, _| parse_get(args),
    },
    Spec {
        name: "step",
        usage: "step <duration> | step --until <condition> [--timeout <duration>]",
        about: "Advances time and reports what changed: serial, LEDs, warnings and the network, and each pin's edge count. `--edges` lists the raw pin edges, and `--edges=nano.D13,nano.D9` those of the named pins. `--chip-time` lists which functions of each sketch took the chip's time, to find what makes a sketch slow. It reads the `.elf` the build leaves beside the firmware. What `play` held is listed first, then what this step did. `--out ball.gif` films the screen, at the speed the real board has. A next step to the same file goes on with the film, so a `press` between the two lands inside it. `--screen @oled` picks one of several screens.",
        parse: |args, _| parse_step(args).map(Command::Step),
    },
    Spec {
        name: "play",
        usage: "play",
        about: "Runs time at real speed and returns at once. Time runs until `pause`, a `step` that runs, the session's stop or a fault. A refused `step`, such as one past the stop, leaves it running. The next `pause` or `step` lists what changed while it ran.",
        parse: |args, _| none(args, Command::Play),
    },
    Spec {
        name: "pause",
        usage: "pause",
        about: "Stops `play`, so time moves only in `step` again. It lists what changed while `play` ran, as `step` does, `--edges` included, and says time is stopped even when nothing changed.",
        parse: |args, _| none(args, Command::Pause),
    },
    Spec {
        name: "snapshot",
        usage: "snapshot",
        about: "What `get` with nothing after it shows.",
        parse: |args, _| none(args, Command::Snapshot),
    },
    Spec {
        name: "expect",
        usage: "expect <condition>",
        about: "Checks a condition now, and fails when it does not hold.",
        parse: |args, _| {
            condition_words(args).and_then(|words| Condition::parse(&words).map(Command::Expect))
        },
    },
];

impl Spec {
    /// Parses the words after the command's name.
    pub fn command(&self, args: &[String], root: &Path) -> Result<Command, String> {
        (self.parse)(args, root).map_err(|reason| format!("{reason}; usage: {}", self.usage))
    }
}

pub fn spec(name: &str) -> Option<&'static Spec> {
    COMMANDS.iter().find(|s| s.name == name)
}

impl Command {
    /// Parses one line. `Ok(None)` for a blank line or a comment.
    pub fn parse(line: &str, root: &Path) -> Result<Option<Command>, String> {
        let words = words(line)?;
        let Some((name, args)) = words.split_first() else {
            return Ok(None);
        };
        let spec = spec(name).ok_or_else(|| {
            let names: Vec<&str> = COMMANDS.iter().map(|s| s.name).collect();
            format!(
                "`{name}` is not a command; the commands are {}",
                names.join(", ")
            )
        })?;
        let to_file = |(k, arg): (usize, &String)| {
            let before: Vec<&str> = args[..k].iter().map(String::as_str).collect();
            (arg == "--out" || arg.starts_with("--out=")) && !takes_text(name, &before)
        };
        let session = match name.as_str() {
            "get" => "`orbe open`, `orbe step 1s`, then `orbe get @lcd --out lcd.png`",
            "step" => "`orbe open`, then `orbe step 1s --out lcd.gif`",
            _ => "",
        };
        if !session.is_empty() && args.iter().enumerate().any(to_file) {
            return Err(format!(
                "`{name} --out` writes a file, and a test writes none. use it in a session: {session}"
            ));
        }
        spec.command(args, root).map(Some)
    }
}

fn none(args: &[String], command: Command) -> Result<Command, String> {
    match args {
        [] => Ok(command),
        _ => Err("takes no arguments".into()),
    }
}

/// The quantity `@world.light` names, `light`.
fn world_name(text: &str) -> Option<&str> {
    text.strip_prefix('@')?
        .strip_prefix(word::WORLD)?
        .strip_prefix('.')
}

fn parse_get(args: &[String]) -> Result<Command, String> {
    match args {
        [] => Ok(Command::Snapshot),
        [path, topic] if path == "network.mqtt" || path == "network.mqtt.retained" => {
            Ok(Command::GetNetwork {
                path: path.clone(),
                topic: Some(topic.clone()),
            })
        }
        [path] if path == "network.mqtt.retained" => {
            Err("takes a topic, such as `network.mqtt.retained cmd/relay`".into())
        }
        [one] if one == word::NETWORK || one.starts_with("network.") => Ok(Command::GetNetwork {
            path: one.clone(),
            topic: None,
        }),
        [one] if one == word::SERIAL => Ok(Command::GetSerial(None)),
        [one] if names_serial(one) => Ref::parse(one).map(|r| Command::GetSerial(Some(r))),
        [one] => {
            if let Some(quantity) = Quantity::parse(one) {
                return Ok(Command::GetWorld(quantity));
            }
            if let Some(name) = world_name(one)
                && let Some(quantity) = Quantity::parse(name)
            {
                return Ok(Command::GetWorld(quantity));
            }
            Ref::parse(one).map(Command::Get)
        }
        [card, file] if card.starts_with('@') && !file.starts_with('-') => Ok(Command::GetFile {
            target: Ref::parse(card)?,
            file: file.clone(),
        }),
        _ => Err("takes one ref, such as `@btn1`, or a world quantity, such as `light`".into()),
    }
}

fn one_ref(args: &[String]) -> Result<Ref, String> {
    match args {
        [r] => Ref::parse(r),
        _ => Err("takes one ref, such as `@btn1`".into()),
    }
}

fn parse_press(args: &[String]) -> Result<Command, String> {
    match args {
        [r] => Ref::parse(r).map(Command::Press),
        [r, x, y] => {
            let target = Ref::parse(r)?;
            let coordinate = |text: &str| {
                text.parse::<u16>().map_err(|_| {
                    format!("`{text}` is not a coordinate; write a whole number from 0, such as 180")
                })
            };
            Ok(Command::Touch(Touch {
                target,
                x: coordinate(x)?,
                y: coordinate(y)?,
            }))
        }
        _ => Err(
            "takes one ref, such as `@btn1`, or a touch controller and a point, such as `@tp 180 90`"
                .into(),
        ),
    }
}

fn parse_set(args: &[String]) -> Result<Command, String> {
    let names = || {
        let names: Vec<&str> = Quantity::ALL.iter().map(|q| q.name()).collect();
        names.join(", ")
    };
    let publish = |name: &str| PUBLISH.contains(&name);
    if let [name, topic, payload] = args
        && publish(name)
    {
        if topic.is_empty() || topic.contains(['+', '#']) {
            return Err(format!(
                "`{topic}` is not a topic to publish on; a topic is not empty and has no `+` or `#`"
            ));
        }
        return Ok(Command::Publish {
            topic: topic.clone(),
            payload: payload.clone(),
            retain: name == "network.mqtt.retain",
        });
    }
    if let [name, ..] = args
        && publish(name)
    {
        return Err(format!(
            "takes a topic and a payload, such as `{name} cmd/relay on`"
        ));
    }
    if let [name, value] = args
        && name.starts_with("network.")
    {
        return Ok(Command::SetNetwork {
            path: name.clone(),
            value: value.clone(),
        });
    }
    let [name, value] = args else {
        return Err(
            "takes a quantity and a value, such as `light 50`, or a part's param and a value, such as `@pot1.position 0.8`"
                .into(),
        );
    };
    let world = world_name(name);
    if let Some(r) = name.strip_prefix('@').filter(|_| world.is_none()) {
        let target = Ref::parse(name)?;
        if !r.contains('.') && !matches!(value.as_str(), "in" | "out") {
            return Err(format!(
                "`{name}` is a part; name its param, such as `{name}.position`"
            ));
        }
        return Ok(Command::SetParam(ParamSet {
            target,
            text: value.clone(),
        }));
    }
    let name = world.unwrap_or(name);
    let quantity = Quantity::parse(name).ok_or_else(|| {
        format!(
            "`{name}` is not a world quantity; the quantities are {}",
            names()
        )
    })?;
    let row = quantity.row();
    let value = value
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| {
            format!(
                "`{value}` is not a number; write {} in {}, such as {}",
                row.name, row.unit, row.default
            )
        })?;
    if !quantity.holds(value) {
        return Err(format!(
            "{} is from {} to {} {}, not {value}",
            row.name, row.min, row.max, row.unit
        ));
    }
    Ok(Command::Set(WorldSet { quantity, value }))
}

/// Whether the word that follows `operands` in a `name` command is text the command reads as it
/// is, so a word there that starts with `-` is never a flag. These are the one word right after
/// `contains`, an LCD line's text, an MQTT topic and payload, and the value `set` takes. Each is
/// a word the command needs, so a flag never stands there. `get network.mqtt` reads the whole
/// broker without a topic, so a word after it that starts with `-` is a flag. `step`'s operands
/// start with `--until`.
pub fn takes_text(name: &str, operands: &[&str]) -> bool {
    match name {
        "set" => match operands {
            [_] => true,
            [name, _] => PUBLISH.contains(name),
            _ => false,
        },
        "get" => operands == ["network.mqtt.retained"],
        "expect" => condition_takes_text(operands),
        "step" => matches!(operands, ["--until", rest @ ..] if condition_takes_text(rest)),
        _ => false,
    }
}

/// [`takes_text`] for the words of a condition, as [`Condition::parse`] reads them. The word
/// after `contains` is text only right after the subject's `contains`, so in `serial contains
/// contains --json` the second `contains` is the text and `--json` a flag.
fn condition_takes_text(words: &[&str]) -> bool {
    matches!(
        words,
        [_, "contains"] | ["network.mqtt"] | ["network.mqtt", _] | ["network.mqtt", _, "contains"]
    ) || matches!(words, [r, "line", _] | [r, "file"] | [r, "file", _, "contains"] if r.starts_with('@'))
}

/// The `set` paths that publish, each followed by a topic and a payload.
const PUBLISH: [&str; 2] = ["network.mqtt.publish", "network.mqtt.retain"];

fn parse_step(args: &[String]) -> Result<Step, String> {
    match args {
        [flag, rest @ ..] if flag == "--until" => {
            // A `--timeout` where the condition reads text, as in `serial contains --timeout=5s`,
            // is that text.
            let text = |words: &[String]| {
                let words: Vec<&str> = words.iter().map(String::as_str).collect();
                condition_takes_text(&words)
            };
            let (words, timeout) = match rest {
                [words @ .., flag, value] if flag == "--timeout" && !text(words) => {
                    (words, Duration::parse(value)?)
                }
                [words @ .., flag] if flag.starts_with("--timeout=") && !text(words) => {
                    (words, Duration::parse(&flag["--timeout=".len()..])?)
                }
                words => (words, UNTIL_TIMEOUT),
            };
            Ok(Step::Until {
                condition: Condition::parse(&condition_words(words)?)?,
                timeout,
            })
        }
        [duration] => Ok(Step::For(Duration::parse(duration)?)),
        _ => Err("takes a duration, such as `100ms`, or `--until <condition>`".into()),
    }
}

/// A condition that arrived as one argument, such as `'@led1 rgb(255,0,0)'` from a shell,
/// splits the way a test line does. Several arguments are already split.
fn condition_words(args: &[String]) -> Result<Vec<String>, String> {
    match args {
        [one] if one.contains(char::is_whitespace) => words(one),
        _ => Ok(args.to_vec()),
    }
}

/// Splits a line at spaces. `"..."` holds spaces, with `\"` and `\\` inside. `'...'` holds
/// spaces and keeps every character, as a shell does, so a test line can quote a comparison
/// the way `orbe expect @led1.i '>' 5mA` does. `#` outside quotes starts a comment.
fn words(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut chars = line.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        match chars.peek() {
            None | Some('#') => return Ok(words),
            Some('"') => {
                chars.next();
                let mut word = String::new();
                loop {
                    match chars.next() {
                        None => return Err("a quote is not closed".into()),
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\')) => word.push(c),
                            _ => return Err("only `\\\"` and `\\\\` escape inside quotes".into()),
                        },
                        Some(c) => word.push(c),
                    }
                }
                words.push(word);
            }
            Some('\'') => {
                chars.next();
                let mut word = String::new();
                loop {
                    match chars.next() {
                        None => return Err("a quote is not closed".into()),
                        Some('\'') => break,
                        Some(c) => word.push(c),
                    }
                }
                words.push(word);
            }
            Some(_) => {
                let mut word = String::new();
                while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                    word.push(c);
                }
                words.push(word);
            }
        }
    }
}
