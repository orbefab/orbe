//! What a person does on the page, for the project's log. A press is one entry from the finger's
//! landing to its lifting. A drag of a knob or a stick is one from its first value until the page
//! says `let_go`, however many it sends between.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use orbe_session::Reply;
use orbe_session::viewer::LET_GO;
use serde_json::{Value, json};

use crate::log;

/// The presses and drags that go on: the scene and the entry of each, by its page and what the
/// hand is on. A page has one drag at a time, which is under an empty name.
#[derive(Default)]
pub(super) struct Gestures(BTreeMap<(u64, String), (PathBuf, Value)>);

fn end((scene, mut entry): (PathBuf, Value)) {
    entry["ms"] = json!(log::now_ms().saturating_sub(entry["at_ms"].as_u64().unwrap_or(0)));
    log::page(&scene, &entry);
}

impl Gestures {
    /// Takes in `text`, a command of `page` on `scene`, now that it ran and got `reply`.
    pub(super) fn saw(&mut self, page: u64, scene: &Path, text: &str, reply: &Reply) {
        let asked: Value = serde_json::from_str(text).unwrap_or_default();
        let cmd = asked["cmd"].as_str().unwrap_or_default();
        if !["press", "release", "set", LET_GO, "play", "pause"].contains(&cmd) {
            return;
        }
        if !log::keeps_page(scene) {
            self.0.clear();
            return;
        }
        let what = asked["ref"].as_str().or(asked["quantity"].as_str());
        let what = what.unwrap_or_default();
        let press = ["press", "release"].contains(&cmd);
        let drags = !asked["drag"].is_null() || cmd == LET_GO;
        let key = (page, if press { what } else { "" }.to_string());
        let known = (press || drags).then(|| self.0.remove(&key)).flatten();
        let ends = ["release", LET_GO].contains(&cmd);
        if ends && known.is_none() {
            return;
        }
        let t_ms = reply.t_ps / 1_000_000_000;
        let (scene, mut entry) = known.unwrap_or_else(|| {
            let entry = json!({
                "kind": "page",
                "at_ms": log::now_ms(),
                "page": page,
                "did": cmd,
                "ref": what,
                "t_ms": [t_ms, t_ms],
            });
            (scene.to_path_buf(), entry)
        });
        entry["t_ms"][1] = json!(t_ms);
        if ends {
            return end((scene, entry));
        }
        entry["error"] = json!(reply.error.as_ref().map(|error| &error.message));
        if !asked["x"].is_null() {
            let point = json!([asked["x"], asked["y"]]);
            if entry["points"].is_null() {
                entry["points"] = json!([point, point]);
            }
            entry["slid"] = json!(entry["slid"] == true || entry["points"][0] != point);
            entry["points"][1] = point;
        }
        if cmd == "set" {
            let was = &mut entry["moved"][what];
            // A stick's values carry where it rests, and the one it springs back to does not.
            if !was["rest"].is_null() && asked["rest"].is_null() {
                was["back"] = asked["value"].clone();
            } else {
                *was =
                    json!({ "from": asked["drag"], "to": asked["value"], "rest": asked["rest"] });
            }
        }
        if drags || (press && reply.error.is_none()) {
            self.0.insert(key, (scene, entry));
        } else {
            end((scene, entry));
        }
    }

    /// Ends what the page `page` still held, or every page when it is `None`.
    pub(super) fn left(&mut self, page: Option<u64>) {
        for (key, gesture) in std::mem::take(&mut self.0) {
            if page.is_none_or(|page| page == key.0) {
                end(gesture);
            } else {
                self.0.insert(key, gesture);
            }
        }
    }
}

/// A finger that slides away and comes back says so, though it ends where it began.
#[test]
fn a_touch_is_one_entry_from_its_first_point_to_its_last() {
    let dir = tempfile::tempdir().unwrap();
    log::turn_on(dir.path());
    let live = orbe_session::Live::new("t", orbe_scene::Files::disk());
    let mut gestures = Gestures::default();
    for x in [10, 90, 10] {
        let press = json!({ "cmd": "press", "ref": "@tp", "x": x, "y": 20 }).to_string();
        let reply = live.report(orbe_session::Data::None);
        gestures.saw(1, &dir.path().join("scene.jsonc"), &press, &reply);
    }
    let (_, entry) = &gestures.0[&(1, "@tp".to_string())];
    assert_eq!(entry["points"], json!([[10, 20], [10, 20]]));
    assert_eq!(entry["slid"], true);
}
