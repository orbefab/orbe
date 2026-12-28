//! A Block's live session for a browser Worker, through `wasm-bindgen`. It runs the scene reader
//! and the session `orbe` runs, and speaks to its viewer in the messages a live session's WebSocket
//! carries. The Worker says how much wall time passed at each `play` tick. The one clock read here
//! only says when a call has run for a tick's worth of wall time, so the Worker can hear a command.
//! `docs/wasm.md` is the guide.

use std::ops::ControlFlow;
use std::path::Path;
use std::time::Duration;

use orbe_session::viewer::{self, Feed, TICK};
use orbe_session::{Command, Files, Live};
use wasm_bindgen::prelude::*;

/// The files of one Block, gathered before it opens.
#[wasm_bindgen]
#[derive(Default)]
pub struct Block {
    own: Vec<(String, Vec<u8>)>,
    /// Each catalog part's files, by `<id>/<path>`.
    parts: Vec<(String, Vec<u8>)>,
}

#[wasm_bindgen]
impl Block {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Block {
        Block::default()
    }

    /// Adds one file: `parts/<id>/<path>` is a file of the catalog part `id`, and any other path
    /// is the Block's own, from its folder, such as `scene.jsonc` or `build/button.ino.hex`.
    pub fn add(&mut self, path: &str, bytes: Vec<u8>) {
        match path.strip_prefix("parts/") {
            Some(part) => self.parts.push((part.to_string(), bytes)),
            None => self.own.push((path.to_string(), bytes)),
        }
    }

    /// The name of each file orbe carries that this Block's parts need and the Worker has not
    /// yet handed to `giveBuiltIn`, such as `esp32s3_rev0_rom.elf`. The package ships each one
    /// beside `worker.js`.
    #[wasm_bindgen(js_name = builtInsNeeded)]
    pub fn built_ins_needed(&self) -> Vec<String> {
        let texts = self
            .own
            .iter()
            .chain(&self.parts)
            .filter(|(path, _)| path == "part.jsonc" || path.ends_with("/part.jsonc"))
            .filter_map(|(_, bytes)| std::str::from_utf8(bytes).ok());
        orbe_scene::built_ins_needed(texts)
            .into_iter()
            .filter(|file| !orbe_scene::has_built_in(file))
            .map(str::to_string)
            .collect()
    }
}

/// Hands this module a file orbe carries, by the name `Block.builtInsNeeded` gave. Throws when
/// the bytes are not that file.
#[wasm_bindgen(js_name = giveBuiltIn)]
pub fn give_built_in(file: &str, bytes: &[u8]) -> Result<(), JsError> {
    orbe_scene::give_built_in(file, bytes).map_err(|text| JsError::new(&text))
}

/// A Block's live session, and the messages it has for its viewer.
#[wasm_bindgen]
pub struct Session {
    live: Live,
    feed: Feed,
    out: Vec<String>,
}

impl Session {
    /// `open`, with the refusal as text.
    pub fn start(name: &str, block: Block) -> Result<Session, String> {
        let files = Files::memory(block.own).with_catalog(block.parts);
        let mut live = Live::new(name, files);
        let reply = live.run(&Command::Open(Path::new("scene.jsonc").to_path_buf()));
        if !reply.ok() {
            return Err(reply.text());
        }
        let mut session = Session {
            live,
            feed: Feed::default(),
            out: Vec::new(),
        };
        let joined = session.feed.join(&session.live);
        session.queue(joined);
        Ok(session)
    }

    /// `tick`, by the clock `now`, in milliseconds.
    pub fn tick_by(&mut self, wall_ms: f64, now: impl Fn() -> f64) -> bool {
        let wall = Duration::try_from_secs_f64(wall_ms / 1000.0).unwrap_or_default();
        let until = now() + tick_ms();
        let pace = self.live.tick_with(wall, &mut |_| {
            if now() < until {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        });
        if pace.is_none() && self.live.playing() {
            let moved = self.feed.moved(&self.live);
            self.queue(moved);
            return false;
        }
        let frame = self.feed.now(&self.live, pace);
        self.queue(frame);
        true
    }

    fn queue(&mut self, messages: impl IntoIterator<Item = serde_json::Value>) {
        self.out
            .extend(messages.into_iter().map(|message| message.to_string()));
    }
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = performance)]
    fn now() -> f64;
}

/// Outside a browser no clock breaks a tick off. A test hands `tick_by` its own.
#[cfg(not(target_arch = "wasm32"))]
fn now() -> f64 {
    0.0
}

#[wasm_bindgen]
impl Session {
    /// Opens the Block's `scene.jsonc` as `orbe open` does in its folder, in a session named
    /// `name`. Its `scene` message and first `frame` wait in `messages`. Throws an `Error` whose
    /// message is the refusal as `orbe open` prints it.
    pub fn open(name: &str, block: Block) -> Result<Session, JsError> {
        Session::start(name, block).map_err(|text| JsError::new(&text))
    }

    /// Runs one command as a viewer sends it, such as `{"id": 1, "cmd": "press", "ref":
    /// "@btn1"}`. Its `reply`, and the frames for what changed, wait in `messages`. Serial text
    /// longer than one frame is several frames.
    pub fn command(&mut self, text: &str) {
        let (reply, message) = viewer::answer(&mut self.live, text);
        self.queue([message]);
        let after = self.feed.after(&self.live, &reply);
        self.queue(after);
    }

    /// One `play` tick, `wall_ms` milliseconds of wall time after the last: the session advances
    /// by that much, with what earlier ticks did not run, up to a little over one tick, and the
    /// tick's frames wait in `messages`. Serial text longer
    /// than one frame is several frames. A paused session does not move.
    ///
    /// A tick that has not ended after 16 ms of wall time returns false at the end of the 1 ms of
    /// simulated time it is in, with a frame only when a switch moved. The next call runs the
    /// rest of it, so the Worker can run a command in between.
    pub fn tick(&mut self, wall_ms: f64) -> bool {
        self.tick_by(wall_ms, now)
    }

    /// Whether `play` runs, so the Worker keeps ticking.
    pub fn playing(&self) -> bool {
        self.live.playing()
    }

    /// The JSON text of each message since the last call, in order.
    pub fn messages(&mut self) -> Vec<String> {
        std::mem::take(&mut self.out)
    }
}

/// The JSON text of the `scene` message of the catalog part `id` drawn on its own, with no
/// session. `parts` holds the files of the part and of every part it is built from, each at
/// `parts/<id>/<path>`. It takes the `Block`, which is freed. Throws an `Error` that lists the
/// findings when the part is missing or does not parse.
#[wasm_bindgen(js_name = partScene)]
pub fn part_scene(id: &str, parts: Block) -> Result<String, JsError> {
    viewer::part_scene(id, parts.parts)
        .map(|message| message.to_string())
        .map_err(|text| JsError::new(&text))
}

/// The JSON text of each part the Block's `scene.jsonc` places, in the file's order. A number
/// is its amount in the param's SI unit. A file is the path as written, and the file need not
/// be there. It takes the `Block`, which is freed. Throws an `Error` that lists the findings
/// as `orbe check` prints them.
#[wasm_bindgen(js_name = sceneParts)]
pub fn scene_parts(block: Block) -> Result<String, JsError> {
    let files = Files::memory(block.own).with_catalog(block.parts);
    match orbe_scene::scene_parts(&files, Path::new("scene.jsonc")) {
        Ok(parts) => {
            serde_json::to_string(&parts).map_err(|error| JsError::new(&error.to_string()))
        }
        Err(found) => Err(JsError::new(&orbe_scene::Diagnostic::list(&found))),
    }
}

/// The JSON text `{"parts": [...], "jumpers": [...]}` of what a person buys to build the Block's
/// `scene.jsonc`, as `orbe sheet --only parts --json` gives it. The `Block` holds every file of
/// the parts it uses. It takes the `Block`, which is freed. Throws an `Error` that lists the
/// findings as `orbe check` prints them.
#[wasm_bindgen(js_name = sheetParts)]
pub fn sheet_parts(block: Block) -> Result<String, JsError> {
    buy_list(block).map_err(|text| JsError::new(&text))
}

/// `sheetParts`, with the refusal as text.
pub fn buy_list(block: Block) -> Result<String, String> {
    let files = Files::memory(block.own).with_catalog(block.parts);
    match orbe_scene::sheet(&files, Path::new("scene.jsonc")) {
        Ok(sheet) => {
            Ok(serde_json::json!({ "parts": sheet.parts, "jumpers": sheet.jumpers }).to_string())
        }
        Err(found) => Err(orbe_scene::Diagnostic::list(&found)),
    }
}

/// The wall time between two `play` ticks, in milliseconds.
#[wasm_bindgen(js_name = tickMs)]
pub fn tick_ms() -> f64 {
    TICK.as_secs_f64() * 1000.0
}

/// The JSON text `{"params": [...], "ratings": [...]}` of what `orbe part` prints for a part's
/// registry record, given as its JSON text: each param's sentence, and what follows each
/// rating's value, such as `, peak`, in the record's order. Throws an `Error` when the record's
/// params or ratings do not read.
#[wasm_bindgen(js_name = partText)]
pub fn part_text(record: &str) -> Result<String, JsError> {
    part_lines(record).map_err(|text| JsError::new(&text))
}

/// `partText`, with the refusal as text.
pub fn part_lines(record: &str) -> Result<String, String> {
    let record: serde_json::Value =
        serde_json::from_str(record).map_err(|error| error.to_string())?;
    let params: Vec<orbe_scene::Param> = serde_json::from_value(record["params"].clone())
        .map_err(|error| format!("params: {error}"))?;
    let ratings: Vec<orbe_scene::Rating> = serde_json::from_value(record["ratings"].clone())
        .map_err(|error| format!("ratings: {error}"))?;
    let params: Vec<String> = params.iter().map(orbe_scene::param_sentence).collect();
    let ratings: Vec<String> = ratings.iter().map(orbe_scene::rating_note).collect();
    Ok(serde_json::json!({ "params": params, "ratings": ratings }).to_string())
}
