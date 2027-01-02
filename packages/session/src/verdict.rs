//! The build verdict `orbe test` ends with: each warning its tests saw, judged by its group,
//! with what the tests drove and read.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use orbe_engine::diagnostic::Group;
use serde::{Deserialize, Serialize};

use crate::reply::Diagnostic;

/// What one open scene showed before it closed: its warnings, its accepts and what a test can
/// drive and read on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub scene: String,
    /// Each warning so far, in scene names. An accept marks its own, and the test marks each
    /// one an `expect warning` line asked for. A notice of a warning to come is left out.
    pub warnings: Vec<Diagnostic>,
    pub accepts: Vec<Accept>,
    /// Each switch, touch controller, live param and world quantity a test can drive, such as
    /// `btn1`, `pot1.position` or `world.temperature`.
    pub inputs: Vec<String>,
    /// Those a line of the test drove.
    #[serde(default)]
    pub driven: Vec<String>,
    /// Those a line after the one the test stopped at drives.
    #[serde(default)]
    pub not_reached: Vec<String>,
    /// Each thing a test can read light, colour, text, motion, sound or a contact from, such as
    /// `led1`, `rgb.green` or `servo`. A catalog board's screen and addressable LEDs count once
    /// the sketch wrote to them. Its other LEDs are in `module_lights`.
    pub outputs: Vec<String>,
    /// Each LED on a module or a board the scene names by id, such as `imu.led`, with that id.
    /// On a catalog one it says the module has power or repeats its input, so it is no output.
    /// On one the project keeps in `parts/` itself, it is.
    #[serde(default)]
    pub module_lights: BTreeMap<String, String>,
    /// Those an `expect` or a `step --until` read. A pin's voltage reads no part.
    #[serde(default)]
    pub read: Vec<String>,
    /// Each held reading that came close to a part's limit.
    #[serde(default)]
    pub near: Vec<crate::reply::NearRead>,
    /// What the run simplified, one sentence each.
    #[serde(default)]
    pub not_checked: Vec<String>,
    /// How long the scene ran, in simulated ps.
    pub ran_ps: u64,
    /// Each board whose sketch never started, by scene name.
    #[serde(default)]
    pub not_started: Vec<String>,
    /// Each of the scene's own LEDs, with the voltage it saw.
    #[serde(default)]
    pub leds: Vec<LedSeen>,
    /// Each board pin the sketch drove with nothing wired to it, such as `nano.D8`.
    #[serde(default)]
    pub unwired: Vec<String>,
    /// Each supply or ground the wiring leaves in doubt, as its pin and what `orbe check` says.
    #[serde(default)]
    pub doubts: Vec<(Vec<String>, String)>,
    /// Each open line of an I2C part, the same way.
    #[serde(default)]
    pub open_lines: Vec<(Vec<String>, String)>,
    /// Each board whose chip ended the run asleep with nothing set to wake it.
    #[serde(default)]
    pub asleep_no_wake: Vec<SleepSeen>,
}

/// A board whose chip ended a run in a sleep with nothing set to wake it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SleepSeen {
    pub name: String,
    /// When it entered that sleep, in simulated ps.
    pub at_ps: u64,
    /// Whether the sleep is deep rather than light.
    pub deep: bool,
}

/// What one of the scene's LEDs saw over a run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LedSeen {
    pub name: String,
    /// It was lit, or carried forward current, or had forward voltage across it at some point.
    pub forward: bool,
    /// The largest reverse voltage across it, in V, 0 when it saw none.
    pub reverse: f64,
}

/// The least reverse voltage that says an LED sat backwards, in V, well over what leakage and
/// wiring leave across one that is off.
const REVERSED: f64 = 1.0;

/// `led1 never lit, and every voltage across it was reverse, up to 4.76 V`, or `None` for an
/// LED some run lit or gave forward voltage.
pub fn reversed(led: &str, runs: &[&LedSeen]) -> Option<String> {
    let reverse = runs.iter().map(|run| run.reverse).fold(0.0, f64::max);
    (!runs.iter().any(|run| run.forward) && reverse >= REVERSED).then(|| {
        format!(
            "{led} never lit, and every voltage across it was reverse, up to {} V",
            crate::reply::number(reverse)
        )
    })
}

/// Something the runs saw that breaks no limit and that a maker needs to know, stated with no
/// cause.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fact {
    /// `led_reversed`, `pin_unwired`, `power_doubt`, `line_open` or `sleep_no_wake`.
    pub kind: &'static str,
    pub refs: Vec<String>,
    pub message: String,
}

/// The facts of every run of one scene: each LED that no run lit and that only ever saw
/// reverse voltage, then the board pins the sketch drove with nothing wired to them, then each
/// supply or ground the wiring leaves in doubt, then each open line of an I2C part.
pub fn facts(runs: &[&Seen]) -> Vec<Fact> {
    let mut found = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    for led in runs.iter().flat_map(|seen| &seen.leds) {
        if !names.contains(&led.name.as_str()) {
            names.push(&led.name);
        }
    }
    for name in names {
        let saw: Vec<&LedSeen> = runs
            .iter()
            .flat_map(|seen| seen.leds.iter().filter(|led| led.name == name))
            .collect();
        if let Some(message) = reversed(name, &saw) {
            found.push(Fact {
                kind: "led_reversed",
                refs: vec![name.to_string()],
                message,
            });
        }
    }
    let mut pins: Vec<String> = Vec::new();
    for pin in runs.iter().flat_map(|seen| &seen.unwired) {
        if !pins.contains(pin) {
            pins.push(pin.clone());
        }
    }
    if !pins.is_empty() {
        found.push(Fact {
            kind: "pin_unwired",
            message: format!(
                "the sketch drove {}, with nothing wired to {}",
                listed(&pins, "and"),
                if pins.len() == 1 { "it" } else { "them" }
            ),
            refs: pins,
        });
    }
    let mut told: Vec<&str> = Vec::new();
    let doubts = (runs.iter().flat_map(|seen| &seen.doubts)).map(|doubt| ("power_doubt", doubt));
    let lines = (runs.iter().flat_map(|seen| &seen.open_lines)).map(|line| ("line_open", line));
    for (kind, (refs, message)) in doubts.chain(lines) {
        if !told.contains(&message.as_str()) {
            told.push(message);
            found.push(Fact {
                kind,
                refs: refs.clone(),
                message: message.clone(),
            });
        }
    }
    let mut asleep: Vec<&SleepSeen> = Vec::new();
    for sleep in runs.iter().flat_map(|seen| &seen.asleep_no_wake) {
        if !asleep.iter().any(|seen| seen.name == sleep.name) {
            asleep.push(sleep);
        }
    }
    for sleep in asleep {
        let mode = if sleep.deep { "deep" } else { "light" };
        let at = crate::duration::shown(sleep.at_ps);
        found.push(Fact {
            kind: "sleep_no_wake",
            refs: vec![sleep.name.clone()],
            message: format!(
                "{} went into {mode} sleep at {at} with nothing set to wake it, so only its reset pin or its supply starts it again",
                sleep.name
            ),
        });
    }
    found
}

/// `a`, `a or b`, or `a, b or c`, with `word` before the last.
pub fn listed<S: AsRef<str>>(items: &[S], word: &str) -> String {
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    match items.as_slice() {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} {word} {last}", rest.join(", ")),
    }
}

/// `unread`, the outputs of one scene no test read, named short. Each goes by the name a line
/// reads it by. A part with more than three gives their number, as `ring (10 of its 16 outputs)`,
/// since the part itself may have no reading. `outputs` holds every output of the scene.
pub fn unread_names(unread: &[&str], outputs: &[&str]) -> Vec<String> {
    const NAMED: usize = 3;
    let top = |name: &str| name.split('.').next().unwrap_or(name).to_string();
    let mut tops: Vec<String> = Vec::new();
    for name in unread {
        if !tops.contains(&top(name)) {
            tops.push(top(name));
        }
    }
    (tops.into_iter())
        .flat_map(|part| {
            let of = |names: &[&str]| -> Vec<String> {
                (names.iter().filter(|name| top(name) == part))
                    .map(|name| name.to_string())
                    .collect()
            };
            let (left, all) = (of(unread), of(outputs));
            match left.len() {
                n if n <= NAMED => left,
                n if n == all.len() => vec![format!("{part} (all {n} of its outputs)")],
                n => vec![format!("{part} ({n} of its {} outputs)", all.len())],
            }
        })
        .collect()
}

/// One `accept` entry of the scene or of a part in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Accept {
    pub warning: String,
    /// The rule of the warning it accepts, for a warning that checks several.
    pub rule: Option<String>,
    /// The pin, part or quantity it names, from the scene, such as `board.led.VDD`.
    pub name: String,
    pub why: String,
    /// The part whose own file accepts it, or `None` for the scene's.
    pub part: Option<String>,
    /// Its bound, as the file writes it, such as `5.25V`.
    pub up_to: Option<String>,
}

impl Accept {
    /// `rating.voltage on lcd.VCC` or `chip.protocol config_in_normal on mod.u`, with its bound.
    pub fn text(&self) -> String {
        let bound = self
            .up_to
            .as_ref()
            .map(|up_to| format!(" up to {up_to}"))
            .unwrap_or_default();
        let rule = self
            .rule
            .as_ref()
            .map(|rule| format!(" {rule}"))
            .unwrap_or_default();
        format!("{}{rule} on {}{bound}", self.warning, self.name)
    }
}

/// A warning an `expect warning` line asked for and found.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub code: String,
    pub rule: Option<String>,
    /// The pin, part or quantity it names, from the scene, such as `lcd.VCC`.
    pub name: String,
}

/// How the verdict files one warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// A build problem nothing accepted or expected, or a solver error.
    Problem,
    /// A build problem or margin warning an `accept` covers.
    Accepted,
    /// A warning an `expect warning` line asked for.
    Expected,
    /// A margin warning, to check on the bench.
    Bench,
    /// An orbe limit, so the build was not fully checked.
    NotChecked,
}

/// Where `d` goes in the verdict. A bad input to the engine is a problem too. An orbe limit
/// stays one when an `expect warning` asked for it: the run still did not check that.
pub fn kind(d: &Diagnostic) -> Kind {
    let group = d.group();
    if group == Some(Group::OrbeLimit) {
        Kind::NotChecked
    } else if d.expected() {
        Kind::Expected
    } else if d.accepted().is_some() {
        Kind::Accepted
    } else {
        match group {
            Some(Group::Margin) => Kind::Bench,
            _ => Kind::Problem,
        }
    }
}

/// The order of a list of problems, by how much each explains. A missing wire can cause every
/// other line, so it comes first. Then comes a reversed supply, which overloads what feeds it. Of
/// two reversed pins the lower one is nearer the supply that is wired backwards.
pub fn by_cause(a: &Diagnostic, b: &Diagnostic) -> Ordering {
    let rank = |d: &Diagnostic| match d.code.as_str() {
        "scene.unconnected" => (0, 0.0),
        "rating.supply_reversed" => (1, d.json["data"]["voltage"].as_f64().unwrap_or(0.0)),
        _ => (2, 0.0),
    };
    let ((first, low), (second, high)) = (rank(a), rank(b));
    first.cmp(&second).then(low.total_cmp(&high))
}

/// `warnings` counted by where the verdict files them, such as `1 problem, 1 accepted`, or
/// `no warnings`.
pub fn counts(warnings: &[Diagnostic]) -> String {
    let mut seen: Vec<(Kind, String)> = Vec::new();
    for d in warnings {
        // A margin warning is about the scene pin, so chips that share one count once.
        let source = if d.group() == Some(Group::Margin) {
            ""
        } else {
            d.source.as_str()
        };
        let key = (
            kind(d),
            format!("{} {}{} {source}", d.code, d.about(), d.json["refs"]),
        );
        if !seen.contains(&key) {
            seen.push(key);
        }
    }
    let count = |want: Kind| seen.iter().filter(|(k, _)| *k == want).count();
    let parts: Vec<String> = [
        (Kind::Problem, "problem", "problems"),
        (Kind::Accepted, "accepted", "accepted"),
        (Kind::Expected, "expected", "expected"),
        (
            Kind::Bench,
            "to check on the bench",
            "to check on the bench",
        ),
        (Kind::NotChecked, "orbe limit", "orbe limits"),
    ]
    .into_iter()
    .filter_map(|(k, one, many)| match count(k) {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    })
    .collect();
    if parts.is_empty() {
        "no warnings".to_string()
    } else {
        parts.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::unread_names;

    /// A part with many lamps stays one short name on the verdict's first line.
    #[test]
    fn unread_outputs_of_one_part_share_a_name() {
        let ring: Vec<String> = (1..=16).map(|k| format!("ring.px{k}")).collect();
        let mut all: Vec<&str> = vec!["led1", "rgb.blue", "rgb.green", "rgb.red"];
        all.extend(ring.iter().map(String::as_str));
        let named = |unread: &[&str]| unread_names(unread, &all).join(", ");
        assert_eq!(named(&[]), "");
        assert_eq!(named(&["led1", "rgb.blue"]), "led1, rgb.blue");
        assert_eq!(named(&["rgb.blue", "rgb.green"]), "rgb.blue, rgb.green");
        assert_eq!(named(&all[1..4]), "rgb.blue, rgb.green, rgb.red");
        assert_eq!(named(&all[4..]), "ring (all 16 of its outputs)");
        assert_eq!(named(&all[6..16]), "ring (10 of its 16 outputs)");
    }
}
