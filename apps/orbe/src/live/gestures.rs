//! What a person does on the page, for the project's log. A press is one entry from the finger's
//! landing to its lifting, and a drag of a slider or a joystick is one from its first value to
//! its last, however many the page sends between.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use orbe_session::{Command, Data, Live, Reading, Reply};
use serde_json::{Value, json};

use super::daemon::wall;
use crate::log;

/// A drag ends once the page has sent no value for this long, since it does not say when a hand
/// lets go.
const REST: Duration = Duration::from_secs(1);

/// One command of a page, before it runs.
pub(super) struct Act {
    /// The page, what the hand does, and the part it does it to.
    key: (u64, &'static str, String),
    command: Command,
    scene: PathBuf,
    /// A param's or a world quantity's path, with its value before and after.
    moved: Option<(String, Value, Value)>,
}

struct Open {
    /// Its number for the writer.
    at: u64,
    scene: PathBuf,
    entry: Value,
    /// The last command, for a drag.
    last: Option<Instant>,
}

/// One entry to write: its number here, the scene, what it says, and whether it is done.
type Note = (u64, PathBuf, Value, bool);

/// The gestures that go on, and the thread that writes each when it starts and when it ends.
#[derive(Default)]
pub(super) struct Gestures {
    open: BTreeMap<(u64, &'static str, String), Open>,
    writer: Option<(Sender<Note>, JoinHandle<()>)>,
    began: u64,
}

fn now_ms() -> u64 {
    u64::try_from(crate::tested::now().as_millis()).unwrap_or(u64::MAX)
}

/// What a param or a world quantity is now.
fn value(live: &mut Live, command: &Command) -> Value {
    let Data::Got(got) = live.run(command).data else {
        return Value::Null;
    };
    match got.value {
        Reading::Param {
            value,
            is_bool: true,
            ..
        } => json!(value != 0.0),
        Reading::Param { value, .. } | Reading::Quantity { value, .. } => json!(value),
        _ => Value::Null,
    }
}

impl Gestures {
    /// What `text`, a command of `page`, is about to do. `None` when no log of `scene` is kept,
    /// or when it only asks for something.
    pub(super) fn act(
        &self,
        live: &mut Live,
        scene: Option<&Path>,
        page: u64,
        text: &str,
    ) -> Option<Act> {
        let scene = scene.filter(|scene| log::keeps_page(scene))?;
        let command = orbe_session::viewer::command(text).1.ok()?;
        let (did, part, read) = match &command {
            Command::Press(target) => ("press", target.path(), None),
            Command::Touch(touch) => ("press", touch.target.path(), None),
            Command::Release(target) => ("press", target.path(), None),
            Command::SetParam(set) => {
                // A joystick moves two params at once, each of a part of its own inside it.
                let path = set.target.path();
                let part = path.split('.').next().unwrap_or_default();
                let to = serde_json::from_str(&set.text).unwrap_or_else(|_| json!(set.text));
                let read = (path.clone(), Command::Get(set.target.clone()), to);
                ("set", part.to_string(), Some(read))
            }
            Command::Set(set) => {
                let path = format!("world.{}", set.quantity.name());
                let read = (
                    path.clone(),
                    Command::GetWorld(set.quantity),
                    json!(set.value),
                );
                ("set", path, Some(read))
            }
            Command::Play => ("play", String::new(), None),
            Command::Pause => ("pause", String::new(), None),
            _ => return None,
        };
        let key = (page, did, part);
        let moved = read.map(|(path, read, to)| {
            let known = self.open.get(&key).map(|open| &open.entry["moved"][&path]);
            let from = match known {
                Some(moved) if !moved.is_null() => moved["from"].clone(),
                _ => value(live, &read),
            };
            (path, from, to)
        });
        Some(Act {
            key,
            command,
            scene: scene.to_path_buf(),
            moved,
        })
    }

    /// Takes `act` in, now that it ran and got `reply`.
    pub(super) fn ran(&mut self, act: Act, reply: &Reply) {
        let Act {
            key,
            command,
            scene,
            moved,
        } = act;
        let t_ms = reply.t_ps / 1_000_000_000;
        let mut open = self.open.remove(&key).unwrap_or_else(|| {
            self.began += 1;
            let mut entry = json!({
                "kind": "page",
                "at_ms": now_ms(),
                "pid": std::process::id(),
                "page": key.0,
                "did": key.1,
                "t_ms": [t_ms, t_ms],
            });
            if !key.2.is_empty() {
                entry["ref"] = json!(format!("@{}", key.2));
            }
            Open {
                at: self.began,
                scene,
                entry,
                last: None,
            }
        });
        let new = open.entry["ms"].is_null() && open.last.is_none();
        open.entry["t_ms"][1] = json!(t_ms);
        if let Some(error) = &reply.error {
            open.entry["error"] = json!(error.message);
        }
        if let (Command::Touch(touch), None) = (&command, &reply.error) {
            let point = json!([touch.x, touch.y]);
            if open.entry["points"].is_null() {
                open.entry["points"] = json!([point, point]);
            }
            open.entry["points"][1] = point;
        }
        if let (Some((path, from, to)), None) = (moved, &reply.error) {
            let was = &mut open.entry["moved"][&path];
            let bound = |key: &str, pick: fn(f64, f64) -> f64| {
                let of = |value: &Value| value.as_f64();
                let first = of(&was[key]).or(of(&from));
                (first.zip(of(&to))).map(|(a, b)| json!(pick(a, b)))
            };
            let (least, most) = (bound("least", f64::min), bound("most", f64::max));
            *was = json!({ "from": from, "to": to });
            if let (Some(least), Some(most)) = (least, most) {
                was["least"] = least;
                was["most"] = most;
            }
        }
        let holds = match command {
            Command::Press(_) | Command::Touch(_) => reply.error.is_none(),
            Command::SetParam(_) | Command::Set(_) => {
                open.last = Some(wall());
                true
            }
            _ => false,
        };
        if !holds {
            self.end(open, now_ms());
        } else {
            if new {
                self.write((open.at, open.scene.clone(), open.entry.clone(), false));
            }
            self.open.insert(key, open);
        }
    }

    /// When the next drag ends, if no value comes.
    pub(super) fn due(&self) -> Option<Instant> {
        let ends = self.open.values().filter_map(|open| open.last);
        ends.min().map(|last| last + REST)
    }

    /// Ends each drag that rests.
    pub(super) fn rest(&mut self) {
        let now = wall();
        let rests = |open: &Open| open.last.is_some_and(|last| last + REST <= now);
        self.end_each(|_, open| rests(open));
    }

    /// Ends what the page `page` still held, or every page when it is `None`.
    pub(super) fn left(&mut self, page: Option<u64>) {
        self.end_each(|of, _| page.is_none_or(|page| page == of));
    }

    fn end_each(&mut self, ends: impl Fn(u64, &Open) -> bool) {
        let keys: Vec<_> = (self.open.iter())
            .filter(|(key, open)| ends(key.0, open))
            .map(|(key, _)| key.clone())
            .collect();
        for open in keys
            .iter()
            .filter_map(|key| self.open.remove(key))
            .collect::<Vec<_>>()
        {
            // A drag ended with its last value.
            let rested = open.last.map_or(0, |last| {
                u64::try_from(wall().duration_since(last).as_millis()).unwrap_or(0)
            });
            self.end(open, now_ms().saturating_sub(rested));
        }
    }

    fn end(&mut self, mut open: Open, at_ms: u64) {
        let began = open.entry["at_ms"].as_u64().unwrap_or(at_ms);
        open.entry["ms"] = json!(at_ms.saturating_sub(began));
        self.write((open.at, open.scene, open.entry, true));
    }

    fn write(&mut self, note: Note) {
        let (writer, _) = self.writer.get_or_insert_with(|| {
            let (writer, notes) = mpsc::channel::<Note>();
            let thread = std::thread::spawn(move || {
                let mut page = log::Page::default();
                for (at, scene, entry, done) in notes {
                    page.write(at, &scene, &entry, done);
                }
            });
            (writer, thread)
        });
        let _ = writer.send(note);
    }

    /// Ends every gesture, and waits until each is written.
    pub(super) fn close(&mut self) {
        self.left(None);
        if let Some((writer, thread)) = self.writer.take() {
            drop(writer);
            let _ = thread.join();
        }
    }
}
