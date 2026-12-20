//! The build verdict `orbe test` ends with: each warning its tests saw, judged by its group,
//! with what the tests drove and read.

use std::collections::BTreeSet;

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
    /// Each scene part outside a board that states a reading, such as `led1`.
    pub outputs: Vec<String>,
    /// Each held reading that came close to a part's limit.
    #[serde(default)]
    pub near: Vec<crate::reply::NearRead>,
    /// What the run simplified, one sentence each.
    #[serde(default)]
    pub not_checked: Vec<String>,
}

/// One `accept` entry of the scene or of a part in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Accept {
    pub warning: String,
    /// The pin, part or quantity it names, from the scene, such as `board.led.VDD`.
    pub name: String,
    pub why: String,
    /// The part whose own file accepts it, or `None` for the scene's.
    pub part: Option<String>,
    /// Its bound, as the file writes it, such as `5.25V`.
    pub up_to: Option<String>,
}

impl Accept {
    /// `rating.voltage on lcd.VCC`, with its bound.
    pub fn text(&self) -> String {
        let bound = self
            .up_to
            .as_ref()
            .map(|up_to| format!(" up to {up_to}"))
            .unwrap_or_default();
        format!("{} on {}{bound}", self.warning, self.name)
    }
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

/// Where `d` goes in the verdict. A bad input to the engine is a problem too.
pub fn kind(d: &Diagnostic) -> Kind {
    let group = d.group();
    if d.expected() {
        Kind::Expected
    } else if d.accepted().is_some() {
        Kind::Accepted
    } else {
        match group {
            Some(Group::OrbeLimit) => Kind::NotChecked,
            Some(Group::Margin) => Kind::Bench,
            _ => Kind::Problem,
        }
    }
}

/// What a test drove and read, by scene name: each input's name, and each part an `expect` or
/// a `step --until` read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exercised {
    pub driven: BTreeSet<String>,
    pub read: BTreeSet<String>,
}

impl Exercised {
    /// The inputs of `seen` this run never drove, and its outputs it never read.
    pub fn missed<'s>(&self, seen: &'s Seen) -> (Vec<&'s str>, Vec<&'s str>) {
        let undriven = seen
            .inputs
            .iter()
            .filter(|input| !self.driven.contains(*input))
            .map(String::as_str)
            .collect();
        let unread = seen
            .outputs
            .iter()
            .filter(|output| !self.read.contains(*output))
            .map(String::as_str)
            .collect();
        (undriven, unread)
    }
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
        let key = (kind(d), format!("{}{} {source}", d.code, d.json["refs"]));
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
