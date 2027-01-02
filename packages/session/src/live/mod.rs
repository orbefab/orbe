//! The session loop: one engine session, and the commands that read and drive it.
//!
//! A read at `now` shows the circuit just before any event at `now`. That is the engine's own
//! rule for a probe, whose row at an accepted step is read before any restart there, and the
//! loop holds pin levels to it too: `get` and `expect` leave out an edge at `now` until time
//! moves past it. So an event at t, an edge or a `press`, shows in reads from t + 1 ps. A step
//! from S to E lists every edge in [S, E] once. `--until` first reads its condition as `get`
//! would at S, and a pin's edge at t that meets it ends the step at t + 1 ps. An LED's `lit`,
//! `dim` and `off` follow its average current over the last 20 ms, or since t = 0 when the
//! session is younger. `@part.i` stays the current at the read.

use orbe_engine::blob::Blobs;
use orbe_engine::netlist::Contact;

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::path::Path;

use orbe_engine::diagnostic::{Diagnostic as EngineDiagnostic, Group, ValueRule};
use orbe_engine::logic::Level as EngineLevel;
use orbe_engine::name::{Name, Quantity, Ref as EngineRef};

use orbe_engine::finite::Finite;
use orbe_engine::{
    DeviceEvent, EdgeCursor, Input, Places, Planned, Probe, Refused, Rejected, Session, Setting,
    Status, SupplyMark, WorldChange,
};
use orbe_model::{Time, Value as FieldValue};
use orbe_scene::{Files, MapAccept, MapParam, OwnGround, RefMap, View};

use crate::command::{Command, ParamSet, Step, Touch, WorldSet};
use crate::condition::Unit;
use crate::currents::Link;
use crate::duration::{Duration, ms_text};
use crate::reply::{
    Code, Colors, Data, Diagnostic, Error, Finding, Got, LcdText, Level, PartState, Reading, Reply,
    Screen, Snapshot, State, Stepped,
};
use crate::target::{
    Ref, Target, angle_reading, digit_reading, hz_reading, lcd_engine, live_params,
    missing_quantity_hint, names, one_engine, reports_hint, resolve, rgb_reading, text_reading,
    touch_engine,
};

mod bound;
mod budget;
pub(crate) mod card;
mod exercise;
mod frame;
mod light;
mod network;
mod serial;
mod step;
mod tone;

pub use budget::{
    SPEED_SHOWN_AFTER, STEP_BUDGET, StepTimeoutHint, TEST_STEP_BUDGET, below_real_time,
    real_time_text, speed_note, test_step_budget,
};
pub use card::Taken;
pub use light::BRIGHTNESS_WINDOW;

#[cfg(test)]
pub(crate) use frame::WorldName;
#[cfg(debug_assertions)]
pub use frame::scenes_built;
pub use frame::{Channels, Currents, FrameState, Glass, OpenWarning, Pace, Sample};
pub(crate) use frame::{LiveParam, WorldQuantity};
pub use network::NetworkLines;
pub use step::{EDGES, EVENTS, Progress};

/// The serial lines a snapshot shows of each port, from the end.
pub const SERIAL_LINES: usize = 10;

pub use bound::narrow;
pub use bound::shows::Against;
use serial::Ports;

/// A named session that holds at most one open scene.
pub struct Live {
    name: String,
    files: Files,
    open: Option<Open>,
    stop: Option<(Duration, String)>,
    /// The command that opens the scene again, which the page shows once the session closed.
    pub reopen: Option<String>,
}

struct Open {
    engine: Session,
    refs: RefMap,
    view: View,
    /// The scene pins each wire end reaches, by the end's name, as the build sheet lists them.
    wire_pins: BTreeMap<String, Vec<String>>,
    channels: frame::Bound,
    /// The ground of each circuit apart from the scene's, which `refs` names as the scene's.
    own_grounds: Vec<OwnGround>,
    /// The links whose currents the engine follows, once a viewer asked for them.
    links: Option<Vec<Link>>,
    /// Each switch's contact edges, as `(at_ps, closed)`, after its initial contact: the
    /// scene's events and each input `apply` landed. Bounce is left out.
    contacts: BTreeMap<String, (bool, Vec<(u64, bool)>)>,
    /// Where a page's last release of a switch landed, which can be after `now`.
    page_released: Option<Time>,
    /// Each touch controller's finger after its last input, by engine part. A controller starts
    /// with no finger on it.
    fingers: Fingers,
    /// Time runs at real speed between commands, since a `play`.
    playing: bool,
    /// Wall time since play began that its ticks have not yet run, at most
    /// [`OWED`](crate::viewer::OWED). Later ticks make it up, up to
    /// [`CATCH_UP`](crate::viewer::CATCH_UP) each.
    owed: std::time::Duration,
    /// The tick a caller of [`Live::tick_with`] broke off, which the next call goes on with.
    broken_off: Option<Tick>,
    /// Wall time since that tick began, which counts for the one after it.
    waited: std::time::Duration,
    /// What `play`'s ticks ran, from where that stretch started. The CLI's next `pause` or
    /// `step` lists it and clears it. A page's `pause` leaves it.
    unlisted: Option<Stepped>,
    /// Each supply pin's low episodes as `open`, a CLI `step` or a `pause` last listed them.
    /// `rating.supply_low` merges a pin's episodes, so its key cannot tell a new one from one
    /// already listed. See [`Self::list_open`].
    listed_supply: Vec<SupplyMark>,
    /// Each gate nothing drives as one of those last listed it.
    listed_gates: BTreeMap<Key, step::ListedGate>,
    /// The `near` marks a reply listed, by code and ref.
    listed_near: BTreeSet<(String, String)>,
    /// The findings when the last step ended, or at `open`. One a step finds at its start but
    /// not here came at an input between them, such as a press's inrush, so it lists in that
    /// step.
    seen: BTreeSet<Key>,
    scene: String,
    stop_ps: u64,
    max_step_ps: u64,
    /// The quantities the engine reports for each engine part, by its flat name.
    reports: BTreeMap<String, Vec<Quantity>>,
    /// Each net a chip pin sits on, and the logic signal that reads it, by its index in the
    /// engine's signals.
    signals: BTreeMap<String, usize>,
    /// The pin each logic signal is named by in `step`'s changes.
    signal_pins: Vec<String>,
    /// What the run simplifies, each with the engine refs whose readings it affects.
    not_checked: Vec<NotChecked>,
    /// The board pins on the net of each pin of an engine part inside a board, such as
    /// `nano.D9` for `#nano__mcu.pin.PB1`.
    pin_names: BTreeMap<String, String>,
    /// Past every edge before `now`. A read leaves out an edge at `now` until time moves
    /// past it.
    edges: EdgeCursor,
    /// Past every edge a step has listed, which is every edge through `now` once a step ran.
    listed: EdgeCursor,
    serial: Ports,
    /// Where each quantity's last `set` landed, which can be after `now`. A frame shows the
    /// value from there on, so a `set` shows while the session is paused.
    world_sets: BTreeMap<orbe_engine::world::Quantity, Time>,
    /// Where each live param's last `set` landed, by engine part, as `world_sets` holds it.
    param_sets: BTreeMap<(String, String), Time>,
    /// Each LED's forward-current integral, sampled as time advances, for its brightness.
    light: light::Log,
    /// The drive frequency of each part whose reading is `"of": "hz"`.
    tone: tone::Log,
    /// The files the scene came from, for a file a condition names, such as `shows`'s rows.
    files: Files,
    /// What the network did, as lines, and each board's link.
    network: network::Log,
    /// Each pin of a board that nothing outside or on the board is wired to.
    unwired: Vec<Unwired>,
    /// What a test can drive and read here, and what its lines drove and read.
    inputs: Vec<exercise::Driven>,
    outputs: Vec<exercise::Output>,
    exercised: exercise::Exercised,
    /// How the network's lines name each board and the access point.
    network_names: network::Names,
    /// Each screen channel's last glass, by what it was drawn from, so a sample draws a glass
    /// only when that moves.
    glass: frame::Drawn,
    /// The `scene` message, once [`Live::scene`] has built it. Nothing it holds changes until the
    /// next `open`: a live param and a world quantity stand there as they started.
    message: OnceCell<serde_json::Value>,
    /// The warnings the reader gave before the run that a test judges, such as
    /// `scene.shorted`, from [`read_warnings`].
    judged: Vec<Diagnostic>,
    /// The supplies and grounds the reader is in doubt about, each as its pin and the message.
    doubts: Vec<(Vec<String>, String)>,
    /// The open lines of I2C parts the reader found, the same way.
    open_lines: Vec<(Vec<String>, String)>,
}

/// A pin of a board that reaches its chip and nothing else.
struct Unwired {
    /// Its scene name, such as `nano.D8`.
    name: String,
    /// The chip signal that reads it, by its index in the engine's signals.
    signal: usize,
}

/// Each touch controller's finger, by engine part.
type Fingers = BTreeMap<String, Finger>;

/// Where a touch controller's finger is: down at `(x, y)`, or lifted from there, and where its
/// last report landed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Finger {
    x: u16,
    y: u16,
    down: bool,
    at: Option<Time>,
    /// When the press that put it down was asked for.
    since: Option<Time>,
}

/// How often a touch controller reports its finger: 10 ms. Hynitron's CST816S datasheet V1.3
/// gives a refresh rate above 100 Hz and no closer figure. A controller scans the panel and
/// reports what a scan saw, so a touch lands at least this long after the controller's
/// previous one, and a press and a release sent together read as a tap of this length.
pub const TOUCH_REPORT: Duration = Duration::from_ms(10);

/// The least time a press made on the page lasts, and the least time from a release to the page's
/// next press of any switch: 80 ms. A sketch that debounces for 50 ms and has a `delay(10)` in its loop
/// can take 70 ms and its button's bounce to see a change.
pub const PAGE_PRESS: Duration = Duration::from_ms(80);

/// What tells two engine diagnostics apart while a session steps, from one place in the engine
/// so every variant's distinguishing fields stay in sync.
type Key = orbe_engine::diagnostic::Key;

fn key(d: &EngineDiagnostic) -> Key {
    d.key()
}

impl Live {
    /// A session that reads the scenes it opens from `files`.
    pub fn new(name: impl Into<String>, files: Files) -> Live {
        Live {
            name: name.into(),
            files,
            open: None,
            stop: None,
            reopen: None,
        }
    }

    /// Stops the scenes this session opens at `stop` instead of the 2-hour stop, so a test
    /// reaches it quickly, and `None` puts the 2-hour stop back. A refusal of a stop the
    /// engine would not run names the variable that set it, such as `ORBE_TEST_STOP`.
    pub fn stop_at(&mut self, stop: Option<(Duration, String)>) {
        self.stop = stop;
    }

    pub fn run(&mut self, command: &Command) -> Reply {
        self.run_with(command, &mut |_| ControlFlow::Continue(()))
    }

    /// `run`, with `during` called after each slice of a `step`. A break stops the step there
    /// with `cancelled`. Slicing changes no result, so the session stands where a shorter
    /// step would have left it. Each command reads files within its own byte budget.
    pub fn run_with(
        &mut self,
        command: &Command,
        during: &mut dyn FnMut(&Progress) -> ControlFlow<()>,
    ) -> Reply {
        orbe_scene::as_command(|| self.run_one(command, during))
    }

    fn run_one(
        &mut self,
        command: &Command,
        during: &mut dyn FnMut(&Progress) -> ControlFlow<()>,
    ) -> Reply {
        let result = match (command, &mut self.open) {
            (Command::Open(scene), _) => self.open(scene),
            (Command::Close, Some(_)) => {
                let at_ps = self
                    .open
                    .as_ref()
                    .map_or(0, |open| open.engine.now().as_ps());
                let saw = self
                    .seen(&[])
                    .map(|seen| crate::verdict::counts(&seen.warnings))
                    .unwrap_or_default();
                self.open = None;
                Ok(Data::Closed { at_ps, saw })
            }
            (_, None) => Err(failed(
                Error::new(Code::NoSession, "no session is open", "run `open` first"),
                Data::None,
            )),
            (Command::Press(r), Some(open)) => open.contact(r, true, open.engine.now()),
            (Command::Touch(touch), Some(open)) => {
                open.touch(&touch.target, Some(touch), open.engine.now())
            }
            (Command::Release(r), Some(open)) => open.release(r, open.engine.now()),
            (Command::Set(set), Some(open)) => open.set(set),
            (Command::SetParam(set), Some(open)) => open.set_param(set),
            (Command::Get(r), Some(open)) => open.get(r).map(Data::Got).map_err(fail),
            (Command::GetPixels(r), Some(open)) => open.get_pixels(r).map(Data::Got).map_err(fail),
            (Command::GetFile { target, file }, Some(open)) => {
                open.get_file(target, file).map_err(fail)
            }
            (Command::GetSerial(r), Some(open)) => open
                .serial_ports(r.as_ref())
                .map(|on| Data::Serial(open.serial.texts(&on)))
                .map_err(fail),
            (Command::GetWorld(quantity), Some(open)) => open.get_world(*quantity),
            (Command::GetNetwork { path, topic }, Some(open)) => {
                open.get_network(path, topic.as_deref())
            }
            (Command::SetNetwork { path, value }, Some(open)) => open.set_network(path, value),
            (
                Command::Publish {
                    topic,
                    payload,
                    retain,
                },
                Some(open),
            ) => open.publish(topic, payload, *retain),
            (Command::Step(step), Some(open)) => open.step_and_list(step, during),
            (Command::Play, Some(open)) => open.play(),
            (Command::Pause, Some(open)) => open.pause(),
            (Command::Snapshot, Some(open)) => open.snapshot().map_err(fail),
            (Command::Expect(condition), Some(open)) => open.expect(condition),
        };
        match result {
            Ok(data) => self.reply(data, None),
            Err(failed) => self.reply(failed.data, Some(failed.error)),
        }
    }

    /// Declares the inputs a script will make, each a command and the time it runs at, in the
    /// order it runs them, so each lands at that time and the steps before it are the ones a
    /// run with the input scheduled there takes. A command that is no input, or one the
    /// session would refuse, declares nothing. The declarations replace any earlier ones still
    /// waiting. Only `orbe test` declares: it knows its script, and a person or a page does not.
    pub fn declare(&mut self, planned: &[(Command, Duration)]) {
        if let Some(open) = self.open.as_mut() {
            open.declare(planned);
        }
    }

    /// Each of `files` against the screen `r`, the one a new screen goes to first. Empty when
    /// one does not read. It counts as a read of the screen.
    pub(crate) fn against(&mut self, r: &crate::target::Ref, files: &[String]) -> Vec<Against> {
        let read = || self.open.as_mut()?.ranked(r, files).ok();
        orbe_scene::as_command(read).unwrap_or_default()
    }

    /// Each input of the open scene that `lines`, which a test stopped before, would drive.
    pub(crate) fn aimed<'a>(&self, lines: impl Iterator<Item = &'a Command>) -> Vec<String> {
        (self.open.as_ref()).map_or(Vec::new(), |open| open.aimed(lines))
    }

    /// A reply with no command behind it, such as a test line that does not parse.
    pub fn refuse(&self, error: Error) -> Reply {
        self.reply(Data::None, Some(error))
    }

    /// A reply that carries what the session's process did for its client, such as a viewer's
    /// address, with the session's time and state.
    pub fn report(&self, data: Data) -> Reply {
        self.reply(data, None)
    }

    /// Looks at where each chip's CPUs stand from now on, until [`Self::end_looks`]. The run stays
    /// the same.
    pub fn look_at_chips(&mut self) {
        if let Some(open) = &mut self.open {
            open.engine.look_at_chips();
        }
    }

    /// Ends the looks, and gives `each` the scene part of each chip, how often its CPUs
    /// stood at each place, and the images it runs.
    pub fn end_looks(&mut self, mut each: impl FnMut(&str, &Places, &[&[u8]])) {
        let Some(open) = &mut self.open else {
            return;
        };
        for (chip, places, images) in open.engine.end_looks() {
            if let Some(part) = network::scene_part(&open.refs, chip.as_str()) {
                each(&part, &places, &images);
            }
        }
    }

    /// The files on an SD card that `data`, the reply to a `get`, is of. `None` when it is of
    /// something else.
    pub fn taken(&self, data: &Data) -> Option<Result<Taken, Error>> {
        let (label, file) = match data {
            Data::Got(got) if matches!(got.value, Reading::Card(_)) => (&got.target, None),
            Data::File { target, file } => (target, Some(file.path.as_str())),
            _ => return None,
        };
        Some(self.open.as_ref()?.taken(label, file))
    }

    /// What the open scene showed in all, for the build verdict, with each warning an
    /// `expect warning` line asked for marked `expected`. The scene goes no further, so a
    /// message still on its way counts up to here. `None` when no scene is open.
    pub fn seen(&mut self, expected: &[crate::verdict::Asked]) -> Option<crate::verdict::Seen> {
        let open = self.open.as_mut()?;
        let missed = open.engine.stop_here();
        let (inputs, driven) = open.inputs();
        let (outputs, module_lights, read) = open.outputs();
        let mut found = match read_probe(&open.engine, &open.refs) {
            Ok(probe) => open.findings(&probe),
            Err(_) => {
                let mut found = open.engine.diagnostics();
                found.extend(open.engine.fault().cloned());
                found
            }
        };
        found.extend(missed);
        let warnings = open
            .shown(&found)
            .into_iter()
            .filter(|d| !d.notice())
            .map(|mut d| {
                if expected.iter().any(|asked| {
                    d.code == asked.code
                        && d.rule() == asked.rule.as_deref()
                        && bound::on_name(&d, &asked.name)
                }) {
                    d.json["expected"] = true.into();
                }
                d
            })
            .collect();
        let (miswired, explained) = open.i2c_miswired();
        let mut open_lines = open.open_lines.clone();
        open_lines.extend(miswired);
        Some(crate::verdict::Seen {
            scene: open.scene.clone(),
            warnings,
            accepts: open
                .refs
                .accepts
                .iter()
                .map(|accept| crate::verdict::Accept {
                    warning: accept.warning.clone(),
                    rule: accept.rule.clone(),
                    name: accept.name.clone(),
                    why: accept.why.clone(),
                    part: accept.part.clone(),
                    up_to: accept.up_to.as_ref().map(|(_, text)| text.clone()),
                })
                .collect(),
            inputs,
            driven,
            not_reached: Vec::new(),
            outputs,
            module_lights,
            read,
            near: open.near(),
            // An SPI bus runs as records only while its SPI hardware drives the pins, so a run
            // that never sent one, such as a sketch that bit-bangs the bus, simplified nothing.
            // A bit-banged bus runs as records only once the firmware shifts bits out on it, and
            // an I2C bus only once its I2C hardware drives the pins.
            not_checked: (open.not_checked.iter())
                .filter(|n| !n.i2c || open.engine.sent_i2c_records())
                .filter(|n| !n.spi || open.engine.sent_spi_records())
                .filter(|n| !n.bang || open.engine.sent_bang_records())
                .map(|n| n.message.clone())
                .collect(),
            ran_ps: open.engine.now().as_ps(),
            not_started: open.not_started(),
            leds: open.leds_seen(),
            unwired: (open.driven_unwired().into_iter())
                .filter(|pin| !explained.contains(pin))
                .collect(),
            doubts: open.doubts.clone(),
            open_lines,
            asleep_no_wake: open.asleep_no_wake(),
        })
    }

    /// Whether time runs between commands, since a `play`.
    pub fn playing(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.playing)
    }

    /// Whether a `play` tick is broken off here and goes on in the next call of
    /// [`Self::tick_with`].
    pub fn mid_tick(&self) -> bool {
        self.open.as_ref().is_some_and(Open::mid_tick)
    }

    /// A page's `pause`. It stops play and leaves what `play` changed for the CLI's next
    /// `pause` or `step`.
    pub(crate) fn pause_from_viewer(&mut self) -> Reply {
        if self.open.is_none() {
            return self.run(&Command::Pause);
        }
        if let Some(open) = self.open.as_mut() {
            open.playing = false;
        }
        self.reply(
            Data::Paced {
                playing: false,
                played: None,
            },
            None,
        )
    }

    /// A page's command. Its press and its release land where [`Open::page_time`] says, so a
    /// sketch sees every quick click.
    pub(crate) fn run_from_viewer(&mut self, command: &Command) -> Reply {
        let result = match (command, &mut self.open) {
            (Command::Pause, _) => return self.pause_from_viewer(),
            (Command::Press(r), Some(open)) => open.contact(r, true, open.page_time(r, true)),
            (Command::Touch(touch), Some(open)) => {
                let at = open.page_time(&touch.target, true);
                open.touch(&touch.target, Some(touch), at)
            }
            (Command::Release(r), Some(open)) => {
                let released = open.release(r, open.page_time(r, false));
                if let Ok(Data::Landed { landed_ps, .. }) = &released {
                    open.page_released = Some(Time::from_ps(*landed_ps));
                }
                released
            }
            _ => return self.run(command),
        };
        match result {
            Ok(data) => self.reply(data, None),
            Err(failed) => self.reply(failed.data, Some(failed.error)),
        }
    }

    /// One `play` tick, `wall` after the one before: advances a playing session by as much
    /// simulated time, with the wall time earlier ticks did not run, up to one
    /// [`TICK`](crate::viewer::TICK) and [`CATCH_UP`](crate::viewer::CATCH_UP) at speed 1, or to
    /// its stop when that is nearer, as a `step` would, and keeps its changes for the CLI's next
    /// `pause` or `step`. What it does not run it carries to the next tick, up to
    /// [`OWED`](crate::viewer::OWED), so a tick that comes late is made up and play stays at
    /// real time, and simulated time since play began never passes the wall time. Play ends at
    /// the stop or a fault. Returns the tick's pace while it still plays.
    pub fn tick(&mut self, wall: std::time::Duration) -> Option<Pace> {
        self.tick_with(wall, &mut |_| ControlFlow::Continue(()))
    }

    /// [`Self::tick`], calling `during` after each 1 ms slice it finishes. When that breaks, the
    /// tick is broken off there and play goes on: the next call, `wall` later, runs the rest of
    /// this tick and no more, so commands get in between and the circuit runs as in one piece.
    /// A tick broken off returns no pace, though [`Self::playing`] still says true.
    pub fn tick_with(
        &mut self,
        wall: std::time::Duration,
        during: &mut dyn FnMut(&Progress) -> ControlFlow<()>,
    ) -> Option<Pace> {
        use crate::viewer::{CATCH_UP, OWED, TICK};
        let open = self.open.as_mut().filter(|open| open.playing)?;
        open.waited = open.waited.saturating_add(wall);
        let tick = open.broken_off.take().unwrap_or_else(|| {
            let wall = std::mem::take(&mut open.waited);
            let due = open.owed.saturating_add(wall);
            let simulated = due.min(TICK + CATCH_UP);
            open.owed = (due - simulated).min(OWED);
            let ps = simulated.as_nanos() as u64 * 1000;
            Tick {
                end_ps: open.stop_ps.min(open.engine.now().as_ps() + ps),
                pace: Pace {
                    ratio: simulated.as_secs_f64() / wall.as_secs_f64().max(f64::EPSILON),
                },
            }
        });
        let left = tick.end_ps - open.engine.now().as_ps();
        let ran = open.step(&Step::For(Duration::from_ps(left)), during);
        let broken_off = matches!(&ran, Err(failed) if failed.error.code == Code::Cancelled);
        open.playing = (ran.is_ok() || broken_off) && open.engine.status() == Status::Running;
        if let Ok(Data::Stepped(stepped)) | Err(Data::Stepped(stepped)) =
            ran.map_err(|failed| failed.data)
        {
            open.hold(stepped);
        }
        if broken_off {
            open.broken_off = Some(tick);
            return None;
        }
        open.playing.then_some(tick.pace)
    }

    fn reply(&self, data: Data, error: Option<Error>) -> Reply {
        let (t_ps, state) = match &self.open {
            None => (0, State::Closed),
            Some(open) => (open.engine.now().as_ps(), open.state()),
        };
        Reply {
            session: self.name.clone(),
            t_ps,
            state,
            data,
            error,
            previous_crash: None,
            pace: None,
            film: None,
            chip_time: None,
        }
    }

    /// Checks the scene as `orbe check` does and opens it. A refused scene leaves the session
    /// that was open as it was.
    fn open(&mut self, scene: &Path) -> Outcome {
        let shown = scene.display().to_string();
        if !self.files.is_file(scene) {
            return Err(fail(Error::missing_scene(scene)));
        }
        let dir = scene.parent().unwrap_or(Path::new(""));
        let mut netlist =
            orbe_scene::read(&self.files, scene).map_err(|found| refused(dir, &shown, found))?;
        if let Some((stop, variable)) = &self.stop {
            let stop = shorter_stop(&netlist.json, *stop, variable).map_err(fail)?;
            let at = |ps: u64| format!("\"stop_ps\": {ps}");
            netlist.json = netlist
                .json
                .replacen(&at(orbe_scene::STOP_PS), &at(stop), 1);
        }
        let judged = read_warnings(&netlist);
        let wire_pins = netlist.wire_pins();
        // What the build already shows, which may be why the engine cannot start.
        let shows = |w: &&orbe_scene::Diagnostic| {
            Group::of(w.code.as_str()) == Some(Group::BuildProblem)
                && netlist.accept_of(w).is_none()
        };
        let shown_of = |of: &[orbe_scene::Diagnostic]| -> Vec<_> {
            of.iter().filter(shows).cloned().collect()
        };
        let [doubts, open_lines] = [&netlist.doubts, &netlist.open_lines].map(|of| shown_of(of));
        let mut found = shown_of(&netlist.warnings);
        found.extend(doubts.iter().chain(&open_lines).cloned());
        let mut open = Open::new(
            &netlist.json,
            &netlist.blobs,
            netlist.refs,
            netlist.view,
            shown.clone(),
            self.files.clone(),
        )
        .map_err(|mut refused| {
            if !found.is_empty() {
                refused.error.hint = "fix the warnings above, then run `open` again".to_string();
                refused.data = Data::Invalid(placed(dir, found));
            }
            refused
        })?;
        open.judged = judged;
        [open.doubts, open.open_lines] = [doubts, open_lines]
            .map(|of| (of.into_iter().map(|w| (scene_refs(&w.refs), w.message))).collect());
        open.wire_pins = wire_pins;
        open.own_grounds = netlist.own_grounds;
        let mut diagnostics =
            open.diagnostics(&read_probe(&open.engine, &open.refs).map_err(fail)?);
        diagnostics.sort_by(crate::verdict::by_cause);
        let data = Data::Opened {
            scene: shown,
            parts: open.refs.top.clone(),
            engine_parts: netlist.parts,
            nets: netlist.nets.len() + open.own_grounds.len(),
            diagnostics,
            made_up: netlist.made_up,
            not_checked: (open.not_checked.iter())
                .filter(|n| !n.records())
                .map(|n| n.message.clone())
                .collect(),
            once_records: (open.not_checked.iter())
                .filter(|n| n.records())
                .map(|n| n.message.clone())
                .collect(),
        };
        self.open = Some(open);
        Ok(data)
    }
}

/// The transient the reader writes, in picoseconds: its stop, max step and grid. They are read
/// from the JSON, so a session parses the netlist once, as it opens it, and hashes its blobs
/// once.
struct Transient {
    stop_ps: u64,
    max_step_ps: u64,
    grid_ps: u64,
}

impl Transient {
    fn of(json: &str) -> Transient {
        let netlist: serde_json::Value =
            serde_json::from_str(json).expect("the reader writes JSON");
        let at = |key: &str| {
            netlist["analysis"]["transient"][key]
                .as_u64()
                .expect("the reader writes a transient")
        };
        Transient {
            stop_ps: at("stop_ps"),
            max_step_ps: at("max_step_ps"),
            grid_ps: at("grid_ps"),
        }
    }
}

/// The engine runs no stop shorter than the scene's max step or trace grid.
fn shorter_stop(json: &str, stop: Duration, variable: &str) -> Result<u64, Error> {
    let transient = Transient::of(json);
    let least = transient.max_step_ps.max(transient.grid_ps);
    let refuse = |message: String, hint: String| Err(Error::new(Code::Usage, message, hint));
    if stop.as_ps() > orbe_scene::STOP_PS {
        return refuse(
            format!("{variable}={stop} is longer than the 2-hour stop"),
            format!(
                "set {variable} to at most {}, or unset it",
                ms_text(orbe_scene::STOP_PS)
            ),
        );
    }
    if stop.as_ps() < least {
        return refuse(
            format!(
                "{variable}={stop} is shorter than {}, the shortest stop the engine runs for this scene",
                ms_text(least)
            ),
            format!("set {variable} to at least {}, or unset it", ms_text(least)),
        );
    }
    Ok(stop.as_ps())
}

/// `found`, each by its file's path from here.
fn placed(dir: &Path, found: Vec<orbe_scene::Diagnostic>) -> Vec<Finding> {
    let placed = found.into_iter().map(|d| orbe_scene::Diagnostic {
        file: dir.join(&d.file).display().to_string(),
        ..d
    });
    placed.map(Finding::new).collect()
}

/// `orbe check`'s findings as one refusal. The code is [`Code::for_findings`]. One finding
/// keeps its own message and hint.
fn refused(dir: &Path, scene: &str, found: Vec<orbe_scene::Diagnostic>) -> Box<Failed> {
    let placed = placed(dir, found);
    let code = Code::for_findings(placed.iter().map(|d| d.code.as_str()));
    let error = match placed.as_slice() {
        [one] => Error::new(code, one.message.clone(), one.hint.clone()),
        many => Error::new(
            code,
            format!("{} errors in {scene}", many.len()),
            "fix each finding, then run `open` again",
        ),
    };
    failed(error, Data::Invalid(placed))
}

/// A live param a `set` turns: its label, such as `pot1.position`, its engine part, its unit
/// and the value, in that unit.
struct ParamInput {
    label: String,
    engine: String,
    field: String,
    unit: String,
    is_bool: bool,
    value: f64,
}

fn world_change(set: &WorldSet, at: Time) -> WorldChange {
    WorldChange {
        quantity: set.quantity,
        at,
        value: Finite::new(set.value).expect("the command's value is finite"),
    }
}

fn param_bounds(spec: &MapParam) -> String {
    if spec.min.is_none() && spec.max.is_none() {
        return match (spec.above, spec.below) {
            (Some(above), Some(below)) => format!("above {above} and below {below}"),
            (Some(above), None) => format!("above {above}"),
            (None, Some(below)) => format!("below {below}"),
            (None, None) => unreachable!("an unbounded value is inside"),
        };
    }
    let fmt = |v: f64| match spec.unit.as_str() {
        "" | "1" => v.to_string(),
        u => format!("{v} {u}"),
    };
    [
        spec.min.map(|min| format!("at least {}", fmt(min))),
        spec.above.map(|above| format!("above {}", fmt(above))),
        spec.max.map(|max| format!("at most {}", fmt(max))),
        spec.below.map(|below| format!("below {}", fmt(below))),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" and ")
}

fn engine_name(name: &str) -> Name {
    Name::new(name).expect("the reader writes valid engine names")
}

/// The engine's columns at `now`. A fault the read meets is the reply, as for a run that
/// faulted.
fn read_probe<'e>(engine: &'e Session, refs: &RefMap) -> Result<Probe<'e>, Error> {
    engine.probe().map_err(|fault| faulted(Some(&fault), refs))
}

/// The reply to `fault`, the one that ended the run or one a probe met.
fn faulted(fault: Option<&EngineDiagnostic>, refs: &RefMap) -> Error {
    let code = fault.map_or("unknown", |d| d.code());
    let radio = fault.is_some_and(|d| radio_without_network(refs, d));
    let hint = if radio {
        "the sketch started the radio and the scene has no `network`. for Wi-Fi, add `network` to scene.jsonc, as `orbe skills get wifi` shows. Bluetooth is not simulated"
    } else {
        "run `get` to see the diagnostics, fix the scene or firmware, then `open` again"
    };
    if !radio && fault.map(EngineDiagnostic::group) == Some(Group::OrbeLimit) {
        return Error::new(
            Code::Stopped,
            format!("the simulation stopped at {code}, which orbe cannot run"),
            "run `get` to see what orbe does not run; the build may still be right, so check that part on the bench",
        );
    }
    Error::new(
        Code::Faulted,
        format!("the simulation faulted with {code}"),
        hint,
    )
}

/// Whether the scene part `top` holds a chip that runs firmware, as a board does.
fn board(refs: &RefMap, top: &str) -> bool {
    refs.parts.iter().any(|(path, part)| {
        (path == top || path.starts_with(&format!("{top}.")))
            && part
                .engine
                .iter()
                .any(|e| matches!(e.kind.as_str(), "atmega328p" | "esp32" | "esp32s3"))
    })
}

/// Whether `d` is a sketch starting the radio in a scene with no `network`. Wi-Fi and Bluetooth
/// start with the same registers, so what it says holds for both.
fn radio_without_network(refs: &RefMap, d: &EngineDiagnostic) -> bool {
    refs.network.is_none()
        && d.code() == "chip.unsupported_setting"
        && d.message_with(&|r| r.to_string()).contains("Wi-Fi")
}

fn quantity(part: &str, quantity: Quantity) -> EngineRef {
    EngineRef::Quantity(engine_name(part), quantity)
}

fn unit_of(quantity: Quantity) -> Unit {
    match quantity {
        Quantity::V => Unit::Volt,
        Quantity::P => Unit::Watt,
        Quantity::Rpm => Unit::Rpm,
        _ => Unit::Ampere,
    }
}

fn level(level: EngineLevel) -> Level {
    match level {
        EngineLevel::High => Level::High,
        EngineLevel::Low => Level::Low,
    }
}

/// A time in ms or s, as replies give it.
fn t(ps: u64) -> String {
    crate::duration::shown(ps)
}

fn rejected(rejected: Rejected, target: &str) -> Error {
    let (code, message, hint) = match rejected {
        Rejected::Ended => (
            Code::Ended,
            "the session has ended".to_string(),
            "run `open` to start again",
        ),
        Rejected::UnknownPart => (
            Code::UnknownRef,
            format!("the engine has no part `{target}`"),
            "",
        ),
        Rejected::NotSettable => (
            Code::NotSettable,
            format!("`{target}` takes no input"),
            "press a switch",
        ),
        Rejected::WrongSetting => (
            Code::WrongSetting,
            format!("`{target}` is not a switch"),
            "press a switch",
        ),
        Rejected::Value(_) => (
            Code::Value,
            format!("the engine refused the value for `{target}`"),
            "",
        ),
        Rejected::PastStop => (
            Code::PastStop,
            "the input would land past the session's stop".to_string(),
            "run `open` to start again",
        ),
        Rejected::NoChange => (
            Code::NoChange,
            format!("`{target}` is already in that state"),
            "",
        ),
        Rejected::Undeclared => (
            Code::NotSettable,
            format!("the scene does not declare {target}"),
            "set it in the scene's \"world\", or use a part that reads it, then `open` again",
        ),
    };
    Error::new(code, message, hint)
}

/// A command that failed, with what it did before it failed, such as a `step`'s changes.
struct Failed {
    error: Error,
    data: Data,
}

type Outcome = Result<Data, Box<Failed>>;

/// One `play` tick: the simulated time it ends at, and its pace.
struct Tick {
    end_ps: u64,
    pace: Pace,
}

fn failed(error: Error, data: Data) -> Box<Failed> {
    Box::new(Failed { error, data })
}

fn fail(error: Error) -> Box<Failed> {
    failed(error, Data::None)
}

/// How to write a param's value. Unit `1` has no suffix, and its scene example sits outside
/// a position's range, so a position is shown as `0.5`.
fn quantity_hint(unit: &str) -> String {
    if unit == "1" {
        return "write the param's value, such as 0.5".to_string();
    }
    format!(
        "write the param's value, such as {}",
        orbe_scene::quantity_example(unit)
    )
}

impl Open {
    fn new(
        json: &str,
        blobs: &Blobs,
        refs: RefMap,
        view: View,
        scene: String,
        files: Files,
    ) -> Result<Open, Box<Failed>> {
        let engine = Session::open_json(json.as_bytes(), blobs).map_err(|refused| {
            let (code, message) = match &refused {
                Refused::Op => (
                    "netlist.analysis",
                    "the netlist has no time to advance".to_string(),
                ),
                Refused::Failed(d) => (
                    d.code(),
                    format!("the engine could not start: {}", d.code()),
                ),
                Refused::Invalid(found) => (
                    found.first().map_or("netlist.syntax", |d| d.code()),
                    "the engine refused the netlist the reader wrote".to_string(),
                ),
            };
            fail(Error::new(
                Code::Engine(code.to_string()),
                message,
                "report this with the scene",
            ))
        })?;
        let transient = Transient::of(json);
        let mut reports: BTreeMap<String, Vec<Quantity>> = BTreeMap::new();
        for column in read_probe(&engine, &refs).map_err(fail)?.refs() {
            if let EngineRef::Quantity(part, q) = column {
                reports
                    .entry(part.as_str().to_string())
                    .or_default()
                    .push(*q);
            }
        }
        let (signals, signal_pins) = signals(&engine, &refs);
        let unwired = unwired(&engine, &refs, &view, &signal_pins);
        let pin_names = pin_names(&refs);
        let edges = engine.edge_cursor();
        let contacts = frame::contacts(json);
        let probe = read_probe(&engine, &refs).map_err(fail)?;
        let light = light::Log::open(&refs, &reports, &probe);
        let mut tone = tone::Log::build(&refs, &reports, &signals);
        tone.note(&probe, engine.now().as_ps());
        drop(probe);
        let network = network::Log::default();
        let network_names = network::Names::new(&engine, &refs);
        let serial = Ports::new(&engine, &refs);
        let mut open = Open {
            engine,
            refs,
            view,
            wire_pins: BTreeMap::new(),
            channels: frame::Bound::default(),
            own_grounds: Vec::new(),
            links: None,
            fingers: Fingers::new(),
            contacts,
            page_released: None,
            playing: false,
            owed: std::time::Duration::ZERO,
            broken_off: None,
            waited: std::time::Duration::ZERO,
            unlisted: None,
            listed_supply: Vec::new(),
            listed_gates: BTreeMap::new(),
            listed_near: BTreeSet::new(),
            seen: BTreeSet::new(),
            scene,
            stop_ps: transient.stop_ps,
            max_step_ps: transient.max_step_ps,
            reports,
            signals,
            signal_pins,
            not_checked: Vec::new(),
            pin_names,
            edges,
            listed: edges,
            serial,
            world_sets: BTreeMap::new(),
            param_sets: BTreeMap::new(),
            light,
            tone,
            files,
            network,
            unwired,
            inputs: Vec::new(),
            outputs: Vec::new(),
            exercised: exercise::Exercised::default(),
            network_names,
            glass: frame::Drawn::default(),
            message: OnceCell::new(),
            judged: Vec::new(),
            doubts: Vec::new(),
            open_lines: Vec::new(),
        };
        open.not_checked = open.simplified();
        open.inputs = open.find_inputs();
        open.outputs = open.find_outputs();
        open.fingers = open
            .refs
            .parts
            .values()
            .filter_map(touch_engine)
            .map(|engine| (engine.to_string(), Finger::default()))
            .collect();
        open.channels = open.bind_channels().map_err(fail)?;
        let probe = read_probe(&open.engine, &open.refs).map_err(fail)?;
        open.listed_supply = open.engine.supply_marks(&probe);
        open.seen = open.findings(&probe).iter().map(key).collect();
        drop(probe);
        Ok(open)
    }

    fn state(&self) -> State {
        match self.engine.status() {
            Status::Running if self.playing => State::Playing,
            Status::Running => State::Paused,
            Status::Stopped => State::Stopped,
            Status::Faulted => State::Faulted,
        }
    }

    /// Whether a part is a board with holes, such as a breadboard. A leg in a hole joins the
    /// hole's net, so the board would otherwise join every net a part plugged into it has.
    fn holed(&self, top: &str) -> bool {
        self.view
            .parts
            .get(&self.refs.parts[top].ty)
            .is_some_and(|data| !data.strips.is_empty())
    }

    /// What the run simplifies where the maker's wiring reaches it, as the engine's coverage
    /// list keeps it.
    fn simplified(&self) -> Vec<NotChecked> {
        not_checked_of(&self.engine.coverage(), &self.pin_names)
    }

    /// The nets that join two or more of the scene's own parts, a board with holes aside.
    fn wired_nets(&self) -> BTreeSet<&str> {
        let mut owners: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for top in self.refs.top.iter().filter(|top| !self.holed(top)) {
            for net in self.refs.parts[top].pins.values().flatten() {
                owners.entry(net).or_default().insert(top);
            }
        }
        owners
            .into_iter()
            .filter(|(_, tops)| tops.len() > 1)
            .map(|(net, _)| net)
            .collect()
    }

    fn play(&mut self) -> Outcome {
        match self.engine.status() {
            Status::Faulted => return Err(fail(self.faulted())),
            Status::Stopped => {
                return Err(fail(Error::new(
                    Code::Ended,
                    format!("the session reached its {} stop", self.stop_name()),
                    "run `open` to start again",
                )));
            }
            Status::Running => {}
        }
        if !self.playing {
            self.owed = std::time::Duration::ZERO;
            self.broken_off = None;
            self.waited = std::time::Duration::ZERO;
        }
        self.playing = true;
        Ok(Data::Paced {
            playing: true,
            played: None,
        })
    }

    /// The CLI's `pause`. Time stops, and what `play` held is listed with `playing` false.
    /// `from_ps` on that list is where the held stretch started.
    fn pause(&mut self) -> Outcome {
        self.playing = false;
        let mut played = self.unlisted.take();
        let listed = match &mut played {
            Some(held) => self.list_open(held),
            None => Ok(()),
        };
        let data = Data::Paced {
            playing: false,
            played,
        };
        match listed {
            Ok(()) => Ok(data),
            Err(error) => Err(failed(error, data)),
        }
    }

    fn resolve(&self, r: &Ref) -> Result<Target, Error> {
        resolve(&self.refs, r, &|engine| {
            self.reports.get(engine).cloned().unwrap_or_default()
        })
    }

    /// Each board of the scene whose sketch has not started.
    fn not_started(&self) -> Vec<String> {
        let mut boards = Vec::new();
        for chip in self.engine.never_started() {
            let name = scene_name(&self.pin_names, &chip);
            let top = name.split('.').next().unwrap_or(&name).to_string();
            if !boards.contains(&top) {
                boards.push(top);
            }
        }
        boards
    }

    /// What each LED saw, but for a catalog board's own, which a maker does not wire, and for
    /// one with a pin nothing is wired to.
    fn leds_seen(&self) -> Vec<crate::verdict::LedSeen> {
        let probe = read_probe(&self.engine, &self.refs).ok();
        let open = exercise::open_leds(&self.refs);
        (self.light.lamps().iter().enumerate())
            .filter(|(_, lamp)| !open.contains(lamp.engine.as_str()))
            .filter(|(_, lamp)| {
                let top = lamp.path.split('.').next().unwrap_or(&lamp.path);
                self.refs.parts[top].own || !board(&self.refs, top)
            })
            .map(|(index, _)| self.light.life(index, &self.engine, probe.as_ref()))
            .collect()
    }

    /// Each scene pin of a board that its sketch drove and that nothing is wired to.
    fn driven_unwired(&self) -> Vec<String> {
        (self.unwired.iter())
            .filter(|pin| self.engine.drove(pin.signal) == Some(true))
            .map(|pin| pin.name.clone())
            .collect()
    }

    /// Each chip still asleep with nothing set to wake it.
    fn asleep_no_wake(&self) -> Vec<crate::verdict::SleepSeen> {
        (self.engine.asleep_no_wake().into_iter())
            .map(|(chip, at, deep)| crate::verdict::SleepSeen {
                name: scene_name(&self.pin_names, &chip),
                at_ps: at.as_ps(),
                deep,
            })
            .collect()
    }

    /// Runtime I2C miswiring facts and the explained bus pins to omit from `driven_unwired`.
    fn i2c_miswired(&self) -> (Vec<(Vec<String>, String)>, BTreeSet<String>) {
        use orbe_engine::MiswiredI2c as M;
        let pin = |p: &str, net: &str| {
            let pins = &self.refs.parts.get(p)?.pins;
            pins.iter()
                .find_map(|(k, v)| (v.as_deref() == Some(net)).then(|| k.clone()))
        };
        let sp = |(p, n): &(String, String)| Some(format!("{p}.{}", pin(p, n)?));
        let unpowered = |p: &str| {
            let pre = format!("{p}.");
            self.judged
                .iter()
                .filter(|d| d.code == "scene.unconnected")
                .any(|d| {
                    d.json["refs"].as_array().is_some_and(|rs| {
                        rs.iter()
                            .filter_map(|r| r.as_str())
                            .any(|r| r == p || r.starts_with(&pre))
                    })
                })
        };
        let (mut items, mut explained) = (Vec::new(), BTreeSet::new());
        for item in self.engine.i2c_miswired(&self.refs.unmodeled_nets) {
            let (part, refs, why) = match item {
                M::Explained(b, n) => {
                    explained.extend(sp(&(b, n)));
                    continue;
                }
                M::WrongPin(p, net, act, exp) => {
                    let (Some(k), Some(a), Some(w)) = (pin(&p, &net), sp(&act), sp(&exp)) else {
                        continue;
                    };
                    explained.insert(w.clone());
                    (
                        p.clone(),
                        vec![format!("{p}.{k}")],
                        format!("`{p}.{k}` is wired to `{a}`, not `{w}`"),
                    )
                }
                M::Swapped(p, nets) => {
                    let (Some(scl), Some(sda)) = (pin(&p, &nets[0]), pin(&p, &nets[1])) else {
                        continue;
                    };
                    (
                        p.clone(),
                        vec![format!("{p}.{sda}"), format!("{p}.{scl}")],
                        format!("`{p}.{sda}` and `{p}.{scl}` are swapped"),
                    )
                }
                M::Neither(p, nets, pair) if !unpowered(&p) => {
                    let (Some(scl), Some(sda)) = (pin(&p, &nets[0]), pin(&p, &nets[1])) else {
                        continue;
                    };
                    if let Some(pair) = pair {
                        explained.extend(pair.iter().filter_map(sp));
                    }
                    let [cw, dw] = nets.each_ref().map(|n| self.refs.wired_nets.contains(n));
                    let why = match (dw, cw) {
                        (false, false) => format!("`{p}` has no wire on {sda} or {scl}"),
                        (true, true) => format!(
                            "`{p}.{sda}` and `{p}.{scl}` are wired, and neither wire reaches a board"
                        ),
                        (true, false) => {
                            format!("`{p}.{sda}` reaches no board and `{p}` has no wire on {scl}")
                        }
                        (false, true) => {
                            format!("`{p}.{scl}` reaches no board and `{p}` has no wire on {sda}")
                        }
                    };
                    (
                        p.clone(),
                        vec![format!("{p}.{sda}"), format!("{p}.{scl}")],
                        why,
                    )
                }
                M::Neither(..) => continue,
            };
            let o = self
                .refs
                .top
                .iter()
                .position(|t| t == &part)
                .unwrap_or(usize::MAX);
            items.push((o, refs, format!("{why}, so `{part}` never answers on I2C")));
        }
        items.sort_by_key(|(o, ..)| *o);
        (
            items.into_iter().map(|(_, r, m)| (r, m)).collect(),
            explained,
        )
    }

    /// The engine's diagnostics, the fault, and each rating and each gate nothing drives through
    /// the probe. One the engine found on an accepted step is the probe's copy, so the time it
    /// still lasts runs to now, not to the last accepted step. A rating over now is the probe's
    /// too.
    fn findings(&self, probe: &Probe) -> Vec<EngineDiagnostic> {
        let mut found = self.engine.diagnostics();
        let mut over = self.engine.over_ratings(probe);
        over.extend(self.engine.undriven_gates(probe));
        let probed: BTreeSet<Key> = over.iter().map(key).collect();
        // The probe's `rating.supply_low` comes with the ratings over now.
        found.retain(|diagnostic| {
            !diagnostic.over_now()
                && !matches!(diagnostic, EngineDiagnostic::RatingSupplyLow(_))
                && !probed.contains(&key(diagnostic))
        });
        found.extend(over);
        found.extend(self.engine.fault().cloned());
        orbe_engine::run_folder::sort_diagnostics(&mut found);
        let passed: Vec<_> = found.iter().filter_map(|d| self.passed_top(d)).collect();
        found.retain(|d| self.passed_top(d).is_none_or(|top| lowest(&passed, &top)));
        found
    }

    /// The scene pin of a supply over its operating maximum, and that maximum. Two chips on one
    /// board pin each have one, and only the lowest is said.
    fn passed_top(&self, d: &EngineDiagnostic) -> Option<(String, f64)> {
        match d {
            EngineDiagnostic::RatingVoltage(over) if d.operating_supply() => {
                Some((scene_name(&self.pin_names, &over.pin), over.high?))
            }
            _ => None,
        }
    }

    /// What the session saw through `probe`, as `open`, `snapshot`, `expect warning` and the
    /// build verdict all read it: [`Self::shown`] of its findings.
    fn diagnostics(&self, probe: &Probe) -> Vec<Diagnostic> {
        self.shown(&self.findings(probe))
    }

    /// `found` in scene names, then each warning the reader gave before the run that a test
    /// judges, such as `scene.shorted`.
    fn shown(&self, found: &[EngineDiagnostic]) -> Vec<Diagnostic> {
        found
            .iter()
            .map(|d| self.diagnostic(d))
            .chain(self.judged.iter().cloned())
            .collect()
    }

    /// `d` in scene names and ms: an engine pin as the scene pin on its net, such as
    /// `nano.D9`, and a part or quantity inside another part by its scene path, such as
    /// `usb.host.i`.
    fn diagnostic(&self, d: &EngineDiagnostic) -> Diagnostic {
        let names = &self.pin_names;
        let mut diagnostic = Diagnostic::named(d, &|r| scene_name(names, r));
        if let Some(accept) = self.accept_of(d) {
            diagnostic.json["accepted"] = accepted_by(accept);
        }
        // A part's accept of its own design names no fix the maker can make.
        let by_design = diagnostic.accepted().is_some_and(|by| by["by"] == "part");
        let margin = crate::reply::margin_json(d.code(), self.card_margin(d)).or_else(|| match d {
            EngineDiagnostic::NetSlowEdge(edge) => Some(crate::reply::slow_edge_margin(edge)),
            EngineDiagnostic::NetUndriven(undriven) => crate::reply::undriven_margin(undriven.rule),
            EngineDiagnostic::ChipProtocol { rule, .. } => crate::reply::protocol_margin(rule),
            EngineDiagnostic::RatingVoltage(excursion) if d.operating_supply() => {
                excursion.high.map(crate::reply::operating_supply_margin)
            }
            EngineDiagnostic::RatingVoltage(_) if d.pulled_up() => {
                Some(crate::reply::pulled_up_margin())
            }
            _ => None,
        });
        if !by_design && let Some(margin) = margin {
            diagnostic.json["margin"] = margin;
        }
        if radio_without_network(&self.refs, d)
            && let Some(message) = diagnostic.json["message"].as_str()
        {
            diagnostic.json["message"] = message
                .replace(
                    "which the model does not simulate",
                    "whose Wi-Fi runs only when the scene has `network` and whose Bluetooth is not simulated",
                )
                .into();
        }
        diagnostic
    }

    /// Each held reading close to a limit so far, in scene names.
    fn near(&self) -> Vec<crate::reply::NearRead> {
        use orbe_engine::name::Ref;
        use orbe_engine::near::Limit;
        let names = &self.pin_names;
        // An LED that only ever saw reverse voltage says so as a fact, so its reading is no
        // margin to keep.
        let leds = std::cell::LazyCell::new(|| self.leds_seen());
        let backwards = |near: &orbe_engine::near::Near| {
            let Ref::Quantity(part, _) = &near.subject else {
                return false;
            };
            near.limit == Limit::VoltageLow
                && (self.light.lamps().iter())
                    .find(|lamp| lamp.engine == part.as_str())
                    .is_some_and(|lamp| {
                        (leds.iter()).any(|led| led.name == lamp.path && !led.forward)
                    })
        };
        let found = self.engine.near();
        let top = |near: &orbe_engine::near::Near| {
            (near.limit == Limit::OperatingHigh)
                .then(|| (scene_name(names, &near.subject), near.value))
        };
        let mut tops: Vec<_> = found.iter().filter_map(top).collect();
        let warned = self.engine.diagnostics();
        tops.extend(warned.iter().filter_map(|d| self.passed_top(d)));
        found
            .iter()
            .filter(|near| !backwards(near))
            .filter(|near| top(near).is_none_or(|top| lowest(&tops, &top)))
            .map(|near| {
                let part = match &near.subject {
                    Ref::Pin(part, _)
                    | Ref::Part(part)
                    | Ref::Quantity(part, _)
                    | Ref::Logic(part, _) => Some(part.as_str()),
                    Ref::Net(_) | Ref::World(_) => None,
                };
                let mapped = part.and_then(|part| {
                    self.refs
                        .parts
                        .iter()
                        .find(|(_, mapped)| mapped.engine.iter().any(|e| e.name == part))
                });
                // A reading on a part inside a board, a scene part that runs firmware, stays
                // inside it: the board's own design sets it, as a module's maker's wiring does not.
                let top = mapped
                    .and_then(|(path, _)| path.split_once('.'))
                    .map(|(top, _)| top);
                let in_board = top.is_some_and(|top| {
                    self.refs.parts.iter().any(|(path, mapped)| {
                        (path == top || path.starts_with(&format!("{top}.")))
                            && mapped.params.keys().any(|k| k == "firmware" || k == "app")
                    })
                });
                // The pin's net, when the reading is a pin's.
                let net = match (&near.subject, mapped) {
                    (Ref::Pin(part, pin), Some((_, mapped))) => mapped
                        .engine
                        .iter()
                        .find(|e| e.name == part.as_str())
                        .and_then(|e| e.pins.get(pin.as_str())),
                    _ => None,
                };
                // Whether a scene part outside the reading's own top part has a pin on `net`.
                let wired = |net: &String| {
                    self.refs.parts.iter().any(|(path, other)| {
                        !path.contains('.')
                            && Some(path.as_str()) != top
                            && other.pins.values().any(|on| on.as_ref() == Some(net))
                    })
                };
                // A board pin's current or power near its rating is the load the maker wired.
                let loaded =
                    matches!(near.limit, Limit::Current | Limit::Power) && net.is_some_and(wired);
                // A board's own reading that a supply the maker wired sets, such as an external
                // feed into its 5V pin, is the maker's too.
                // A battery feeds it through its own internal resistance.
                let fed = net.is_some_and(|net| {
                    self.refs.parts.iter().any(|(path, other)| {
                        let feeder = path.split('.').next().unwrap_or(path);
                        let behind = |from: &String| {
                            self.refs.parts.iter().any(|(path, inner)| {
                                path.split('.').next() == Some(feeder)
                                    && inner.engine.iter().any(|r| {
                                        r.kind == "resistor"
                                            && r.pins.values().any(|on| on == from)
                                            && r.pins.values().any(|on| on == net)
                                    })
                            })
                        };
                        Some(feeder) != top
                            && other.engine.iter().any(|e| {
                                let out = match e.kind.as_str() {
                                    "voltage_source" => "p",
                                    "linear_regulator" => "out",
                                    _ => return false,
                                };
                                (e.pins.get(out)).is_some_and(|from| from == net || behind(from))
                            })
                    })
                });
                let inside = in_board && !loaded && !fed;
                // A pin inside a module that no scene part's pin reaches, such as its own
                // regulator's output, is the module's design.
                let module = !in_board
                    && top.is_some()
                    && net.is_some_and(|net| {
                        !self.refs.parts.iter().any(|(path, other)| {
                            !path.contains('.')
                                && other.pins.values().any(|on| on.as_ref() == Some(net))
                        })
                    });
                let card = mapped.and_then(|(_, mapped)| {
                    mapped
                        .margin
                        .iter()
                        .find(|m| m.warning == near.limit.code())
                });
                crate::reply::NearRead::named(
                    near,
                    &|r| scene_name(names, r),
                    crate::reply::Place {
                        inside,
                        module,
                        board: in_board,
                    },
                    card,
                )
            })
            .collect()
    }

    /// Each near mark no reply listed yet, which it now counts as listed.
    fn unlisted_near(&mut self) -> Vec<crate::reply::NearRead> {
        let near = self.near();
        near.into_iter()
            .filter(|n| self.listed_near.insert((n.code().to_string(), n.at())))
            .collect()
    }

    /// The `margin` entry for `d`'s code on the card of the part `d` is about, when that card
    /// gives one.
    fn card_margin(&self, d: &EngineDiagnostic) -> Option<&orbe_scene::Margin> {
        use orbe_engine::name::Ref;
        let part = d.subjects().iter().find_map(|r| match r {
            Ref::Pin(part, _) | Ref::Part(part) | Ref::Quantity(part, _) | Ref::Logic(part, _) => {
                Some(part.as_str().to_string())
            }
            Ref::Net(_) | Ref::World(_) => None,
        })?;
        self.refs
            .parts
            .values()
            .find(|mapped| mapped.engine.iter().any(|e| e.name == part))?
            .margin
            .iter()
            .find(|margin| margin.warning == d.code())
    }

    /// The `accept` entry that covers `d`: one with its code that names what `d` is about, its
    /// pin, part, net or quantity, and whose `up_to`, when it has one, bounds its reading. A
    /// network warning that names no station's chip is the scene's network's, so any entry with
    /// its code covers it. A notice of a warning to come is covered as the warning would be.
    fn accept_of(&self, d: &EngineDiagnostic) -> Option<&MapAccept> {
        let subjects: Vec<String> = d.subjects().iter().map(ToString::to_string).collect();
        let network = d.code().starts_with("network.") && d.refs().is_empty();
        self.refs.accepts.iter().find(|accept| {
            accept.warning == d.code()
                && accept.rule.as_deref() == d.rule()
                && (network || subjects.iter().any(|r| accept.refs.contains(r)))
                && accept.up_to.as_ref().is_none_or(|(most, _)| {
                    d.bounded().is_some_and(|reading| reading.abs() <= *most)
                })
        })
    }

    fn declare(&mut self, planned: &[(Command, Duration)]) {
        let mut fingers = self.fingers.clone();
        let planned: Vec<Planned> = planned
            .iter()
            .filter_map(|(command, at)| {
                let at = Time::from_ps(at.as_ps());
                let mut finger = |r: &Ref, touch: Option<&Touch>| {
                    let (_, engine, finger, input) =
                        self.touch_input(r, touch, at, &fingers).ok()?;
                    fingers.insert(engine, finger);
                    Some(input)
                };
                let input = match command {
                    Command::Press(r) => self.contact_input(r, true, at).ok()?.2,
                    Command::Touch(touch) => finger(&touch.target, Some(touch))?,
                    Command::Release(r) if self.touch_part(r).is_some() => finger(r, None)?,
                    Command::Release(r) => self.contact_input(r, false, at).ok()?.2,
                    Command::SetParam(set) => self.param_input(set, at).ok()?.1,
                    Command::Set(set) => return Some(Planned::World(world_change(set, at))),
                    _ => return None,
                };
                Some(Planned::Input(input))
            })
            .collect();
        self.engine.declare(&planned);
    }

    /// If `path` is a child key of an `ir_remote`, returns `(remote_engine, contact_key, code)`.
    pub(super) fn remote_key(&self, path: &str) -> Option<(String, String, u8)> {
        let (parent, key) = path.rsplit_once('.')?;
        let holder = self.refs.parts.get(parent)?;
        let &(code, _) = holder.keymap.get(key)?;
        let engine = holder
            .engine
            .iter()
            .find(|e| e.kind == "ir_remote")?
            .name
            .clone();
        let contact_key = format!("{engine}::{key}");
        Some((engine, contact_key, code))
    }

    /// The input a `press` or a `release` of `r` makes at `at`, the part's path, and its key in
    /// `self.contacts`.
    fn contact_input(
        &self,
        r: &Ref,
        pressed: bool,
        at: Time,
    ) -> Result<(String, String, Input), Error> {
        let Target::Part(path) = self.resolve(r)? else {
            return Err(Error::new(
                Code::NotSettable,
                format!("{r} is not a part"),
                "press a switch by its part name, such as `@btn1`",
            ));
        };
        if let Some((engine, contact_key, code)) = self.remote_key(&path) {
            let input = Input {
                part: engine_name(&engine),
                at,
                setting: Setting::Event(DeviceEvent {
                    name: "key".to_string(),
                    fields: vec![
                        ("code".to_string(), FieldValue::Int(i64::from(code))),
                        ("down".to_string(), FieldValue::Bool(pressed)),
                    ],
                }),
            };
            return Ok((path, contact_key, input));
        }
        let engine = one_engine(&path, &self.refs.parts[&path], Code::NotSettable)?;
        let contact = if pressed {
            Contact::Closed
        } else {
            Contact::Open
        };
        let input = Input {
            part: engine_name(&engine),
            at,
            setting: Setting::Contact(contact),
        };
        Ok((path, engine, input))
    }

    /// Where a page's press or release of `r` asks to land: now, or [`PAGE_PRESS`] after the
    /// release or the press before it when that is later and before the session's stop. So quick
    /// clicks line up one after the other. A press of a switch also lands that long after the
    /// page's last release of any other: a busy device takes both at one moment, and a keypad's
    /// sketch misses a key that goes down as another comes up. A finger that moves on the glass
    /// moves now.
    fn page_time(&self, r: &Ref, pressed: bool) -> Time {
        let now = self.engine.now();
        let last = match self.touch_part(r) {
            Some((_, engine)) => self.fingers.get(&engine).and_then(|finger| {
                let at = if finger.down { finger.since } else { finger.at };
                Some((at?.as_ps(), finger.down))
            }),
            None => (self.contact_input(r, pressed, now).ok())
                .and_then(|(_, key, _)| self.contacts.get(key.as_str())?.1.last().copied()),
        };
        let other = (self.page_released).filter(|_| pressed && self.touch_part(r).is_none());
        let from = last
            .filter(|(_, was)| *was != pressed)
            .map(|(at, _)| at)
            .max(other.map(Time::as_ps))
            .map_or(0, |at| at.saturating_add(PAGE_PRESS.as_ps()));
        if from < self.stop_ps {
            now.max(Time::from_ps(from))
        } else {
            now
        }
    }

    /// Opens the switch `r`, or lifts the finger off a touch controller, at `at`.
    fn release(&mut self, r: &Ref, at: Time) -> Outcome {
        match self.touch_part(r) {
            Some(_) => self.touch(r, None, at),
            None => self.contact(r, false, at),
        }
    }

    fn contact(&mut self, r: &Ref, pressed: bool, at: Time) -> Outcome {
        if pressed && let Some((path, _)) = self.touch_part(r) {
            return Err(fail(Error::new(
                Code::Usage,
                format!("`{path}` is a touch controller, which a finger presses at a point"),
                format!("press it at a point in its coordinates, such as `press @{path} 180 90`"),
            )));
        }
        let (path, contact_key, input) = self.contact_input(r, pressed, at).map_err(fail)?;
        let engine = input.part.as_str().to_string();
        if contact_key != engine
            && let Some((initial, edges)) = self.contacts.get(&contact_key)
        {
            let was = edges.last().map_or(*initial, |(_, down)| *down);
            if was == pressed {
                return Err(fail(rejected(Rejected::NoChange, &path)));
            }
        }
        let applied = self.engine.apply(&input).map_err(|e| {
            fail(match (&e, live_params(&self.refs.parts[&path]).first()) {
                (Rejected::WrongSetting, Some(param)) => Error::new(
                    Code::WrongSetting,
                    format!("`{path}` is not pressed, its `{param}` is set"),
                    format!("set it, as in `set @{path}.{param} <value>`"),
                ),
                _ => rejected(e, &path),
            })
        })?;
        self.note_moved(&engine);
        if let Some((_, edges)) = self.contacts.get_mut(&contact_key) {
            edges.push((applied.at.as_ps(), pressed));
        }
        let data = Data::Landed {
            target: path,
            pressed,
            landed_ps: applied.at.as_ps(),
        };
        match applied.status {
            Status::Faulted => Err(failed(self.faulted(), data)),
            _ => Ok(data),
        }
    }

    /// The part `r` names and its engine part, when that part is a touch controller.
    fn touch_part(&self, r: &Ref) -> Option<(String, String)> {
        let Ok(Target::Part(path)) = self.resolve(r) else {
            return None;
        };
        let engine = touch_engine(&self.refs.parts[&path])?.to_string();
        Some((path, engine))
    }

    /// The input a finger on the touch controller `r` makes at `at`, or a report period after
    /// the controller's last report when that is later: down at `touch`'s point, or lifted from
    /// where `fingers` holds it when `touch` is `None`. Returns the part's path, its engine part
    /// and the finger after the input.
    fn touch_input(
        &self,
        r: &Ref,
        touch: Option<&Touch>,
        at: Time,
        fingers: &Fingers,
    ) -> Result<(String, String, Finger, Input), Error> {
        let Some((path, engine)) = self.touch_part(r) else {
            let Target::Part(path) = self.resolve(r)? else {
                return Err(Error::new(
                    Code::NotSettable,
                    format!("{r} is not a part"),
                    "press a touch controller by its part name at a point, such as `press @tp 180 90`",
                ));
            };
            return Err(Error::new(
                Code::NotSettable,
                format!("`{path}` is not a touch controller, so it takes no point"),
                "only a touch controller, such as a CST816, takes a point",
            ));
        };
        let last = fingers.get(&engine).copied().unwrap_or_default();
        let at = last.at.map_or(at, |last| {
            at.max(Time::from_ps(
                last.as_ps().saturating_add(TOUCH_REPORT.as_ps()),
            ))
        });
        let finger = match touch {
            Some(touch) => Finger {
                x: touch.x,
                y: touch.y,
                down: true,
                at: Some(at),
                since: last.since.filter(|_| last.down).or(Some(at)),
            },
            None if last.down => Finger {
                down: false,
                at: Some(at),
                ..last
            },
            None => {
                return Err(Error::new(
                    Code::NoChange,
                    format!("no finger is on `{path}`"),
                    format!("put one down first, such as `press @{path} 180 90`"),
                ));
            }
        };
        let input = Input {
            part: engine_name(&engine),
            at,
            setting: Setting::Event(DeviceEvent {
                name: "touch".into(),
                fields: vec![
                    ("x".into(), FieldValue::Int(finger.x.into())),
                    ("y".into(), FieldValue::Int(finger.y.into())),
                    ("down".into(), FieldValue::Bool(finger.down)),
                ],
            }),
        };
        Ok((path, engine, finger, input))
    }

    /// Puts a finger down on the touch controller `r` at `touch`'s point, or moves it there, or
    /// lifts it when `touch` is `None`.
    fn touch(&mut self, r: &Ref, touch: Option<&Touch>, at: Time) -> Outcome {
        let (path, engine, finger, input) = self
            .touch_input(r, touch, at, &self.fingers)
            .map_err(fail)?;
        let applied = self.engine.apply(&input).map_err(|e| {
            let error = match e {
                Rejected::Value(ValueRule::Span { max }) => Error::new(
                    Code::Value,
                    format!(
                        "the engine refused the point ({}, {}) for `{path}`",
                        finger.x, finger.y
                    ),
                    format!("a touch controller takes x and y from 0 to {max}"),
                ),
                other => rejected(other, &path),
            };
            fail(error)
        })?;
        let finger = Finger {
            at: Some(applied.at),
            ..finger
        };
        self.note_moved(&engine);
        self.fingers.insert(engine, finger);
        let data = Data::Touched {
            target: path,
            x: finger.x,
            y: finger.y,
            down: finger.down,
            landed_ps: applied.at.as_ps(),
        };
        match applied.status {
            Status::Faulted => Err(failed(self.faulted(), data)),
            _ => Ok(data),
        }
    }

    fn set(&mut self, set: &WorldSet) -> Outcome {
        let change = world_change(set, self.engine.now());
        self.note_world(set.quantity.name());
        let applied = match self.engine.set(&change) {
            Err(Rejected::NoChange) => {
                let landed_ps = self
                    .engine
                    .world()
                    .schedule(set.quantity)
                    .and_then(|schedule| schedule.events().last())
                    .map(|event| event.at.as_ps())
                    .unwrap_or(0);
                return Ok(Data::Set {
                    quantity: set.quantity,
                    value: set.value,
                    landed_ps,
                    already: true,
                    dropped: 0,
                });
            }
            Err(error) => return Err(fail(rejected(error, set.quantity.name()))),
            Ok(applied) => applied,
        };
        self.world_sets.insert(set.quantity, applied.at);
        let data = Data::Set {
            quantity: set.quantity,
            value: set.value,
            landed_ps: applied.at.as_ps(),
            already: applied.already,
            dropped: applied.dropped,
        };
        match applied.status {
            Status::Faulted => Err(failed(self.faulted(), data)),
            _ => Ok(data),
        }
    }

    /// Turns a part's live param, such as a potentiometer's position, from now on. The engine
    /// moves the field in place, so the next step solves with it.
    /// The input `set` makes at `at`, and the param it turns.
    fn param_input(&self, set: &ParamSet, at: Time) -> Result<(ParamInput, Input), Error> {
        let set = &*self.card_moved(set);
        let (label, engine, spec) = self.live_param(&set.target, Code::NotSettable)?;
        let value = self.param_value(set, &label, &spec)?;
        let field = spec.field.expect("a live param names its field");
        let input = Input {
            part: engine_name(&engine),
            at,
            setting: Setting::Level {
                field: field.clone(),
                value: Finite::new(value).expect("the command's value is finite"),
            },
        };
        let param = ParamInput {
            label,
            engine,
            field,
            unit: spec.unit,
            is_bool: spec.is_bool,
            value,
        };
        Ok((param, input))
    }

    /// The value `set` gives its param, in the param's unit, inside its range. A count, such as an
    /// encoder's detents, also sits on its step.
    fn param_value(&self, set: &ParamSet, label: &str, spec: &MapParam) -> Result<f64, Error> {
        if spec.is_bool {
            return match set.text.trim() {
                "true" => Ok(1.0),
                "false" => Ok(0.0),
                _ => Err(Error::new(
                    Code::Usage,
                    format!("{label} takes true or false, not `{}`", set.text),
                    format!("set {label} to true or false"),
                )),
            };
        }
        let value = match orbe_scene::parse_quantity(&set.text, &spec.unit) {
            Ok(value) => value,
            Err(reason) => {
                return Err(Error::new(
                    Code::Usage,
                    format!("{reason}; {}", quantity_hint(&spec.unit)),
                    format!("write {label} in its unit"),
                ));
            }
        };
        let inside = spec.min.is_none_or(|min| value >= min)
            && spec.max.is_none_or(|max| value <= max)
            && spec.above.is_none_or(|above| value > above)
            && spec.below.is_none_or(|below| value < below);
        if !inside {
            let bounds = param_bounds(spec);
            return Err(Error::new(
                Code::Value,
                format!("{label} is {bounds}, not {value}"),
                format!("set {label} to a value {bounds}"),
            ));
        }
        if spec.unit == "1"
            && let Some(step) = spec.step
        {
            let lower = spec.min.or(spec.above);
            let anchor = lower.unwrap_or(0.0);
            if !orbe_scene::on_step(value, anchor, step) {
                let from = lower.map(|lo| format!(" from {lo}")).unwrap_or_default();
                return Err(Error::new(
                    Code::Value,
                    format!("{label} moves in steps of {step}{from}, not {value}"),
                    format!("set {label} to a multiple of {step}{from}"),
                ));
            }
        }
        Ok(value)
    }

    /// Turns a part's live param, such as a potentiometer's position, from now on. The engine
    /// moves the field in place, so the next step solves with it.
    fn set_param(&mut self, set: &ParamSet) -> Outcome {
        let (param, input) = self.param_input(set, self.engine.now()).map_err(fail)?;
        let ParamInput {
            label,
            engine,
            field,
            unit,
            is_bool,
            value,
        } = param;
        let name = input.part.clone();
        self.note_set(&engine, &field);
        let data = |landed_ps: u64, already: bool| Data::SetParam {
            target: label.clone(),
            value,
            unit: unit.clone(),
            is_bool,
            landed_ps,
            already,
        };
        let applied = match self.engine.apply(&input) {
            Err(Rejected::NoChange) => {
                let landed_ps = self
                    .engine
                    .part_level(&name, &field)
                    .and_then(|level| level.schedule.events().last())
                    .map_or(0, |event| event.at.as_ps());
                return Ok(data(landed_ps, true));
            }
            Err(error) => return Err(fail(rejected(error, &label))),
            Ok(applied) => applied,
        };
        self.param_sets.insert((engine, field), applied.at);
        let data = data(applied.at.as_ps(), false);
        match applied.status {
            Status::Faulted => Err(failed(self.faulted(), data)),
            _ => Ok(data),
        }
    }

    /// The live param `r` names: its label, such as `pot1.position`, its engine part and its
    /// range. `code` is the caller's for a param fixed for the run.
    fn live_param(&self, r: &Ref, code: Code) -> Result<(String, String, MapParam), Error> {
        let (path, param, spec) = match self.resolve(r)? {
            Target::Param { path, param, spec } => (path, param, spec),
            Target::Part(path) => {
                let live = live_params(&self.refs.parts[&path]);
                let hint = if let Some(param) = live.first() {
                    format!("name the param, such as `{r}.{param}`")
                } else {
                    let inner = crate::target::inner_live_params(&self.refs, &path);
                    let cards = crate::target::inner_cards(&self.refs, &path);
                    match (inner.first(), cards.first()) {
                        (Some(param), Some(card)) => format!(
                            "name the param, such as `{r}.{param}`, or `set {r}.{card} out` / `in`"
                        ),
                        (Some(param), None) => format!("name the param, such as `{r}.{param}`"),
                        (None, _) => format!("`{path}` has no live param"),
                    }
                };
                return Err(Error::new(
                    code,
                    format!("{r} is a part, not one of its params"),
                    hint,
                ));
            }
            _ => {
                return Err(Error::new(
                    code,
                    format!("{r} is not a param"),
                    "name a part's live param, such as a potentiometer's `@pot1.position`",
                ));
            }
        };
        let label = format!("{path}.{param}");
        let part = &self.refs.parts[&path];
        if !spec.live {
            let live = live_params(part);
            let hint = match live.as_slice() {
                [] => "change it in the scene, then run `open` again".to_string(),
                live => format!(
                    "change it in the scene, then run `open` again; `{path}`'s live params are {}",
                    live.join(", ")
                ),
            };
            return Err(Error::new(
                code,
                format!(
                    "`{label}` is fixed for the run; only a live param changes while the session runs"
                ),
                hint,
            ));
        }
        let engine = match &spec.engine {
            Some(engine) => engine.clone(),
            None => one_engine(&path, part, code)?,
        };
        Ok((label, engine, spec))
    }

    fn get_world(&self, quantity: orbe_engine::world::Quantity) -> Outcome {
        let Some(value) = self.engine.world().before(quantity, self.engine.now()) else {
            return Err(fail(rejected(Rejected::Undeclared, quantity.name())));
        };
        Ok(Data::World { quantity, value })
    }

    fn faulted(&self) -> Error {
        faulted(self.engine.fault(), &self.refs)
    }

    /// The digit `path` shows. Each of `seg_a` through `seg_g` is one LED lamp. A segment
    /// counts when a viewer sees it glow, above the `digit` reading's `above`, or above the
    /// segment's `dim` reading when the part states none.
    pub(super) fn shown_digit(&self, path: &str) -> Result<String, Error> {
        let probe = read_probe(&self.engine, &self.refs)?;
        self.digit_on(path, &probe)
    }

    /// The digit `path` shows on `probe`, as [`Self::shown_digit`] says.
    fn digit_on(&self, path: &str, probe: &Probe) -> Result<String, Error> {
        let mut indices = Vec::new();
        for letter in crate::digit::LETTERS {
            let child = format!("{path}.{}", crate::digit::segment(letter));
            let Some(index) = self.light.position(&child) else {
                return Err(Error::new(
                    Code::NoReading,
                    format!("`{path}` has no segment `{letter}`"),
                    "a digit reading needs segments seg_a through seg_g, each an LED",
                ));
            };
            indices.push(index);
        }
        let above = self.refs.parts[path]
            .readings
            .get(orbe_scene::word::DIGIT)
            .and_then(|reading| reading.above.as_ref())
            .filter(|above| above.unit == "A")
            .map_or(self.light.lamps()[indices[0]].dim, |above| above.value);
        let seen = self.light.seen(&indices, probe, above);
        let lit: Vec<&str> = crate::digit::LETTERS
            .into_iter()
            .zip(seen)
            .filter_map(|(letter, seen)| seen.then_some(letter))
            .collect();
        Ok(crate::digit::shown(&lit))
    }

    /// `get`, and for a screen each pixel of its glass, so the client can write it.
    fn get_pixels(&self, r: &Ref) -> Result<Got, Error> {
        let mut got = self.get(r)?;
        if let Reading::Screen(screen) = &mut got.value {
            screen.pixels = Some(self.glass565(r)?);
        }
        Ok(got)
    }

    fn get(&self, r: &Ref) -> Result<Got, Error> {
        let resolved = self.resolve(r)?;
        let notes = self.notes_on(&resolved);
        let (target, value) = match resolved {
            Target::Pin { path, pin, net } => {
                let value = self.pin(&path, &pin, net.as_deref())?;
                (format!("{path}.{pin}"), value)
            }
            Target::Quantity {
                path,
                engine,
                quantity: q,
            } => (
                format!("{path}.{}", q.as_str()),
                Reading::Quantity {
                    unit: unit_of(q),
                    value: self.read(&quantity(&engine, q))?,
                },
            ),
            Target::Brightness { path } => {
                let index = self.light.require(&self.refs, &path)?;
                let glow = self
                    .light
                    .glow(index, &read_probe(&self.engine, &self.refs)?);
                (
                    format!("{path}.brightness"),
                    Reading::Brightness {
                        value: glow.amperes,
                        over_ps: glow.over_ps,
                    },
                )
            }
            Target::MatrixBrightness { path } => (
                format!("{path}.brightness"),
                Reading::Quantity {
                    unit: Unit::Ampere,
                    value: self.matrix_brightness(&path),
                },
            ),
            Target::Color {
                path,
                reading,
                engine,
            } => (
                format!("{path}.{reading}"),
                Reading::Color(self.colors(&engine)),
            ),
            Target::Hertz { path } => {
                let index = self.tone.position(&path).ok_or_else(|| {
                    Error::new(
                        Code::NoReading,
                        format!("`{path}` has no frequency reading"),
                        "the part file's reading `of` `hz` needs a voltage the engine reports",
                    )
                })?;
                let hz = self.tone.hz(index, self.engine.now().as_ps());
                (
                    format!("{path}.{}", self.tone.reading(index)),
                    Reading::Quantity {
                        unit: Unit::Hertz,
                        value: hz,
                    },
                )
            }
            Target::Angle {
                path,
                reading,
                engine,
            } => (
                format!("{path}.{reading}"),
                Reading::Quantity {
                    unit: Unit::Degree,
                    value: self.angle_of(&engine),
                },
            ),
            Target::Screen {
                path,
                reading,
                engine,
            } => (
                format!("{path}.{reading}"),
                Reading::Screen(self.screen(&engine)),
            ),
            Target::Text {
                path,
                reading,
                engine,
            } => (
                format!("{path}.{reading}"),
                Reading::Text(self.lcd_text(&engine)),
            ),
            Target::Backlight {
                path,
                reading,
                engine,
            } => (
                format!("{path}.{reading}"),
                Reading::Backlight(self.lcd_backlight(&engine)),
            ),
            Target::Digit { path } => (
                format!("{path}.digit"),
                Reading::Shown(self.shown_digit(&path)?),
            ),
            Target::Wifi {
                path,
                engine,
                ip: false,
            } => (format!("{path}.wifi"), self.wifi(&engine)),
            Target::Wifi {
                path,
                engine,
                ip: true,
            } => (
                format!("{path}.wifi.ip"),
                Reading::Address(self.wifi_ip(&engine)),
            ),
            Target::Param { .. } => {
                let (label, engine, spec) = self.live_param(r, Code::NoReading)?;
                let field = spec.field.as_deref().expect("a live param names its field");
                let level = self
                    .engine
                    .part_level(&engine_name(&engine), field)
                    .expect("a live param's part has a level");
                let value = level.schedule.before(self.engine.now()).si.get();
                (
                    label,
                    Reading::Param {
                        unit: spec.unit,
                        value,
                        is_bool: spec.is_bool,
                    },
                )
            }
            Target::Part(path) => {
                if crate::target::digit_reading(&self.refs.parts[&path]) {
                    return Ok(Got {
                        target: path.clone(),
                        value: Reading::Shown(self.shown_digit(&path)?),
                        notes,
                    });
                }
                let value = self.part(&path)?.ok_or_else(|| {
                    Error::new(
                        Code::NoReading,
                        format!("`{path}` has no reading of its own"),
                        match self.refs.parts[&path].pins.keys().next() {
                            Some(hole) if self.holed(&path) => {
                                format!("read one of its holes, such as `{path}.{hole}`")
                            }
                            _ => {
                                let mut lead: Vec<String> =
                                    crate::target::inner_cards(&self.refs, &path)
                                        .into_iter()
                                        .map(|card| format!("`@{path}.{card}` (its files)"))
                                        .collect();
                                lead.extend(
                                    crate::target::inner_live_params(&self.refs, &path)
                                        .into_iter()
                                        .map(|param| format!("`@{path}.{param}`")),
                                );
                                let offered = names(
                                    Some(&self.refs),
                                    &path,
                                    &self.refs.parts[&path],
                                    &[],
                                    &|engine| self.reports.get(engine).cloned().unwrap_or_default(),
                                );
                                if lead.is_empty() {
                                    format!("read one of its {offered}")
                                } else {
                                    format!("read {}, or one of its {offered}", lead.join(", "))
                                }
                            }
                        },
                    )
                })?;
                (path, value)
            }
        };
        Ok(Got {
            target,
            value,
            notes,
        })
    }

    /// The note of each simplification that affects a reading of `target`: one that names its
    /// pin's net, or one of its part's engine parts for a reading of the part.
    fn notes_on(&self, target: &Target) -> Vec<String> {
        let parts = |path: &str| -> Vec<String> {
            (self.refs.parts.get(path).into_iter())
                .flat_map(|part| &part.engine)
                .filter_map(|engine| Name::new(&engine.name).ok())
                .map(|name| EngineRef::Part(name).to_string())
                .collect()
        };
        let read: Vec<String> = match target {
            Target::Pin { net: Some(net), .. } => (Name::new(net).ok())
                .map(|name| EngineRef::Net(name).to_string())
                .into_iter()
                .collect(),
            Target::Quantity { engine, .. } => (Name::new(engine).ok())
                .map(|name| EngineRef::Part(name).to_string())
                .into_iter()
                .collect(),
            Target::Part(path) | Target::Brightness { path } => parts(path),
            _ => Vec::new(),
        };
        // An I2C bus runs as records only while its I2C hardware drives the pins, so its note
        // goes beside a reading only then.
        let i2c: Vec<String> = if self.not_checked.iter().any(|n| n.i2c) {
            (self.engine.i2c_records_nets().iter())
                .map(ToString::to_string)
                .collect()
        } else {
            Vec::new()
        };
        // So does an SPI bus, while its SPI hardware drives `SCK` and `MOSI`, and a bit-banged
        // bus while its port drives its clock and data pins.
        let spi = self.engine.spi_records_now();
        let bang = self.engine.bang_records_now();
        (self.not_checked.iter())
            .filter(|n| read.iter().any(|r| n.affects.contains(r)))
            .filter(|n| !n.i2c || read.iter().any(|r| i2c.contains(r)))
            .filter(|n| !n.spi || spi)
            .filter(|n| !n.bang || bang)
            .map(|n| n.message.clone())
            .collect()
    }

    /// A column the engine probes, or why the ref has none, such as `i` on a chip.
    fn column(&self, path: &str, engine: &str, q: Quantity) -> Result<EngineRef, Error> {
        let reported = self.reports.get(engine).map_or(&[][..], Vec::as_slice);
        if reported.contains(&q) {
            return Ok(quantity(engine, q));
        }
        let hint = match self.refs.parts.get(path) {
            Some(part) => missing_quantity_hint(Some(&self.refs), path, part, reported, &|name| {
                self.reports.get(name).cloned().unwrap_or_default()
            }),
            None => reports_hint(path, reported),
        };
        Err(Error::new(
            Code::NoReading,
            format!("the engine reports no `{path}.{}`", q.as_str()),
            hint,
        ))
    }

    /// A column `column` checked, or a net, which is always one.
    fn read(&self, column: &EngineRef) -> Result<f64, Error> {
        Ok(read_probe(&self.engine, &self.refs)?
            .get(column)
            .expect("a checked column")
            .get())
    }

    fn level_before_now(&self, signal: usize) -> Level {
        let now = self.engine.now();
        let at_now = self.engine.edges_since(self.edges).and_then(|(edges, _)| {
            edges
                .iter()
                .find(|e| e.signal == signal && e.at == now)
                .copied()
        });
        match at_now {
            Some(edge) if edge.level == EngineLevel::High => Level::Low,
            Some(_) => Level::High,
            None => level(self.engine.levels()[signal]),
        }
    }

    fn pin(&self, path: &str, pin: &str, net: Option<&str>) -> Result<Reading, Error> {
        let net = net.ok_or_else(|| self.not_simulated(path, pin))?;
        Ok(Reading::Pin {
            level: self.signals.get(net).map(|&k| self.level_before_now(k)),
            v: self.read(&EngineRef::Net(engine_name(net)))?,
        })
    }

    /// Why a pin on no engine net has no reading, with a pin of the same part that has a
    /// level, else a voltage.
    fn not_simulated(&self, path: &str, pin: &str) -> Error {
        let part = &self.refs.parts[path];
        if let Some(net) = part.loose.get(pin) {
            let open = (self.refs.parts.iter())
                .filter(|(_, part)| part.loose.values().any(|on| on == net))
                .find_map(|(name, part)| Some((name, part.open.as_ref()?)));
            return Error::new(
                Code::NoReading,
                format!("`{path}.{pin}` has no voltage, because nothing on its net sets one"),
                match open {
                    Some((name, why)) => format!("`{name}` joins nothing, because {why}"),
                    None => format!("wire `{path}.{pin}` to a part, or read another pin"),
                },
            );
        }
        let pins = &part.pins;
        let leveled = pins
            .iter()
            .find(|(_, net)| net.as_ref().is_some_and(|n| self.signals.contains_key(n)));
        let hint = match leveled.or_else(|| pins.iter().find(|(_, net)| net.is_some())) {
            Some((other, _)) => {
                format!("read a pin the engine simulates, such as `@{path}.{other}`")
            }
            None => format!("`{path}` has no pin the engine simulates"),
        };
        Error::new(
            Code::NoReading,
            format!("`{path}.{pin}` is not simulated"),
            hint,
        )
    }

    /// The shaft angle of engine part `engine`, in degrees.
    fn angle_of(&self, engine: &str) -> f64 {
        self.engine
            .angle(&engine_name(engine))
            .expect("a part with a reading of angle is a servo")
    }

    /// The colours engine part `engine`, an LED chain, last latched, red then green then blue.
    fn colors(&self, engine: &str) -> Colors {
        let leds = self
            .engine
            .leds(&engine_name(engine))
            .expect("a part with a reading of rgb is an LED chain");
        let chain = leds.chain();
        assert_eq!(chain.order, "grb", "a chain latches green, red, blue");
        Colors {
            leds: chain.pixels.iter().map(|&[g, r, b]| [r, g, b]).collect(),
            latched_ps: leds.latched().map(|at| at.as_ps()),
        }
    }

    /// What engine part `engine`, a screen, shows now.
    pub(super) fn screen(&self, engine: &str) -> Screen {
        let display = self
            .engine
            .display(&engine_name(engine))
            .expect("a part with a reading of screen is a display");
        let panel = display.panel();
        let pixels = display.pixels();
        let lit = orbe_engine::display::lit_count(&panel, &pixels);
        let rows = orbe_engine::display::art(&panel, &pixels)
            .lines()
            .map(str::to_string)
            .collect();
        let brightness = (panel.kind == "max7219")
            .then(|| orbe_engine::device::max7219::dot_brightness(&panel, &display.image()));
        Screen {
            kind: panel.kind.to_string(),
            width: panel.width,
            height: panel.height,
            on: panel.flags.display_on && !panel.flags.sleep && !panel.flags.reset,
            lit,
            rows,
            brightness,
            settings: panel
                .settings
                .iter()
                .map(|(name, value)| (name.to_string(), value))
                .collect(),
            pixels: None,
        }
    }

    /// Screen engine names at or under `path`, ordered left-to-right by local `x` placement
    /// inside `path` so a chained module (such as a 4-in-1 MAX7219) stitches in visual order.
    pub(super) fn ordered_screen_engines(&self, path: &str) -> Vec<String> {
        let found = crate::target::screen_engines(&self.refs, path);
        if found.len() <= 1 {
            return found.into_iter().map(|(_, engine)| engine).collect();
        }
        let mut positioned: Vec<(f64, String, String)> = found
            .into_iter()
            .map(|(desc, engine)| {
                let x = self.relative_x(path, &desc).unwrap_or(0.0);
                (x, desc, engine)
            })
            .collect();
        positioned.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        positioned
            .into_iter()
            .map(|(_, _, engine)| engine)
            .collect()
    }

    /// Local X offset of descendant `desc` inside ancestor `root`, from `self.view.instances`.
    fn relative_x(&self, root: &str, desc: &str) -> Option<f64> {
        fn find<'a>(
            instances: &'a [orbe_scene::Instance],
            segs: &[&str],
        ) -> Option<&'a orbe_scene::Instance> {
            let (first, rest) = segs.split_first()?;
            let inst = instances.iter().find(|inst| inst.name == *first)?;
            if rest.is_empty() {
                Some(inst)
            } else {
                find(&inst.children, rest)
            }
        }
        let root_segs: Vec<&str> = root.split('.').collect();
        let mut current = find(&self.view.instances, &root_segs)?;
        let suffix = desc.strip_prefix(root)?.strip_prefix('.')?;
        let mut x = 0.0;
        for seg in suffix.split('.') {
            current = current.children.iter().find(|inst| inst.name == seg)?;
            if let Some(placement) = current.placement {
                x += placement.at[0];
            }
        }
        Some(x)
    }

    /// Reads one screen or stitches a horizontal row of same-height screens left-to-right.
    pub(super) fn screens(&self, engines: &[String]) -> Screen {
        if let [one] = engines {
            return self.screen(one);
        }
        let tiles: Vec<Screen> = engines.iter().map(|engine| self.screen(engine)).collect();
        let first = &tiles[0];
        let height = first.height;
        let width: u16 = tiles.iter().map(|tile| tile.width).sum();
        let lit: usize = tiles.iter().map(|tile| tile.lit).sum();
        let on = tiles.iter().any(|tile| tile.on);
        let rows: Vec<String> = (0..usize::from(height))
            .map(|r| {
                tiles
                    .iter()
                    .map(|tile| tile.rows.get(r).map_or("", String::as_str))
                    .collect::<String>()
            })
            .collect();
        let brightness = tiles.iter().all(|tile| tile.brightness.is_some()).then(|| {
            (0..usize::from(height))
                .map(|r| {
                    tiles
                        .iter()
                        .flat_map(|tile| {
                            tile.brightness
                                .as_ref()
                                .and_then(|grid| grid.get(r))
                                .into_iter()
                                .flatten()
                                .copied()
                        })
                        .collect()
                })
                .collect()
        });
        Screen {
            kind: first.kind.clone(),
            width,
            height,
            on,
            lit,
            rows,
            brightness,
            settings: first.settings.clone(),
            pixels: None,
        }
    }

    /// Average forward current (amperes) of lit dots on a MAX7219 matrix, or `0.0` when dark.
    pub(super) fn matrix_brightness(&self, path: &str) -> f64 {
        let engines = self.ordered_screen_engines(path);
        if engines.is_empty() {
            return 0.0;
        }
        let screen = self.screens(&engines);
        let Some(grid) = &screen.brightness else {
            return 0.0;
        };
        let (mut sum, mut count) = (0.0, 0usize);
        for &a in grid.iter().flatten() {
            if a > 0.0 {
                sum += a;
                count += 1;
            }
        }
        if count == 0 { 0.0 } else { sum / count as f64 }
    }

    /// The visible 16×2 character lines of an `hd44780` or `hd44780_i2c` engine part.
    pub(super) fn lcd_text(&self, engine: &str) -> LcdText {
        let display = self
            .engine
            .display(&engine_name(engine))
            .expect("a part with a reading of text is a character LCD");
        let panel = display.panel();
        let frame = display.image();
        let lines = orbe_engine::device::hd44780::visible_lines(&panel, &frame);
        let backlight = orbe_engine::device::hd44780::backlight_on(&panel);
        let on = orbe_engine::device::hd44780::text_visible(&panel);
        LcdText {
            lines,
            on,
            backlight,
        }
    }

    /// Whether an `hd44780` or `hd44780_i2c` engine part's backlight is lit.
    pub(super) fn lcd_backlight(&self, engine: &str) -> bool {
        let display = self
            .engine
            .display(&engine_name(engine))
            .expect("a part with a reading of backlight is a character LCD");
        orbe_engine::device::hd44780::backlight_on(&display.panel())
    }

    /// A part's own reading: its 7-segment digit, character LCD text, screen glass, or its light
    /// state, brightness, colours, relay contact, frequency, shaft angle and engine quantities.
    /// `None` when it has none.
    fn part(&self, path: &str) -> Result<Option<Reading>, Error> {
        let part = &self.refs.parts[path];
        if digit_reading(part) {
            let probe = read_probe(&self.engine, &self.refs)?;
            return Ok(self.digit_on(path, &probe).ok().map(Reading::Shown));
        }
        if text_reading(part).is_some() {
            return Ok(lcd_engine(&self.refs, path)
                .ok()
                .map(|engine| Reading::Text(self.lcd_text(&engine))));
        }
        let screens = self.ordered_screen_engines(path);
        if !screens.is_empty() {
            return Ok(Some(Reading::Screen(self.screens(&screens))));
        }
        if let Some(engine) = card::engine(part) {
            return Ok(Some(Reading::Card(self.card_files(engine))));
        }
        let contact = self.contact_closed(path);
        let engine = one_engine(path, part, Code::NoReading).ok();
        let color = engine
            .as_deref()
            .and_then(|engine| rgb_reading(part).map(|_| self.colors(engine)));
        let probe = read_probe(&self.engine, &self.refs)?;
        let mut quantities: Vec<(String, Unit, f64)> = engine
            .as_deref()
            .map(|engine| {
                self.reports
                    .get(engine)
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|&q| {
                        let value = probe.get(&quantity(engine, q)).expect("a reported column");
                        (q.as_str().to_string(), unit_of(q), value.get())
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Some(name) = hz_reading(part)
            && let Some(index) = self.tone.position(path)
        {
            let hz = self.tone.hz(index, self.engine.now().as_ps());
            quantities.push((name.to_string(), Unit::Hertz, hz));
        }
        if let Some(engine) = engine.as_deref()
            && let Some(name) = angle_reading(part)
        {
            quantities.push((name.to_string(), Unit::Degree, self.angle_of(engine)));
        }
        let glow = self
            .light
            .position(path)
            .map(|index| self.light.glow(index, &probe));
        let state = glow.map(|glow| glow.state);
        let brightness = glow.map(|glow| (glow.amperes, glow.over_ps));
        Ok(
            (state.is_some() || contact.is_some() || color.is_some() || !quantities.is_empty())
                .then_some(Reading::Part {
                    state,
                    brightness,
                    color,
                    contact,
                    quantities,
                }),
        )
    }

    /// The part's relay contact, closed when its coil current is past pull-in. `None` when the
    /// part states no contact reading.
    pub(super) fn contact_closed(&self, path: &str) -> Option<bool> {
        Some(self.level_before_now(self.contact_signal(path).ok()?) == Level::High)
    }

    /// The logic signal of the one relay under `path`.
    pub(super) fn contact_signal(&self, path: &str) -> Result<usize, Error> {
        let part = &self.refs.parts[path];
        if !part
            .readings
            .values()
            .any(|reading| reading.of == "contact")
        {
            return Err(Error::new(
                Code::NoReading,
                format!("`{path}` states no contact reading"),
                format!("{path} has no readings entry of `contact`"),
            ));
        }
        let Some(engine) = relay_engine(&self.refs, path) else {
            return Err(Error::new(
                Code::NoReading,
                format!("`{path}` has no relay contact"),
                format!("`{}` has no relay", part.ty),
            ));
        };
        let want = format!("#{engine}.logic.contact");
        self.engine
            .signals()
            .iter()
            .position(|signal| signal.to_string() == want)
            .ok_or_else(|| {
                Error::new(
                    Code::NoReading,
                    format!("the engine reports no `{path}` contact"),
                    format!("`{engine}` has no contact signal"),
                )
            })
    }

    fn snapshot(&self) -> Result<Data, Error> {
        let wired = self.wired_nets();
        let mut parts = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        for top in &self.refs.top {
            let part = &self.refs.parts[top];
            let pins: Vec<(String, Reading)> = part
                .pins
                .iter()
                .filter(|_| part.engine.is_empty() && !self.holed(top))
                .filter_map(|(pin, net)| {
                    let net = net.as_deref().filter(|n| wired.contains(n))?;
                    Some((pin.clone(), self.pin(top, pin, Some(net)).ok()?))
                })
                .collect();
            let value = self.part(top)?;
            // The notes of what it shows: its own reading, and each pin it lists.
            let mut read = Vec::new();
            if value.is_some() {
                read.push(Target::Part(top.clone()));
            }
            read.extend(pins.iter().map(|(pin, _)| Target::Pin {
                path: top.clone(),
                pin: pin.clone(),
                net: part.pins.get(pin).cloned().flatten(),
            }));
            for target in &read {
                for note in self.notes_on(target) {
                    if !notes.contains(&note) {
                        notes.push(note);
                    }
                }
            }
            parts.push(PartState {
                name: top.clone(),
                ty: part.ty.clone(),
                value,
                pins,
            });
        }
        let mut serial = self.serial.texts(&self.serial.all());
        for port in &mut serial {
            let lines: Vec<&str> = port.text.lines().collect();
            port.text = lines[lines.len().saturating_sub(SERIAL_LINES)..].join("\n");
        }
        let mut diagnostics = self.diagnostics(&read_probe(&self.engine, &self.refs)?);
        diagnostics.sort_by(crate::verdict::by_cause);
        Ok(Data::Snapshot(Snapshot {
            scene: self.scene.clone(),
            parts,
            serial,
            diagnostics,
            notes,
        }))
    }
}

/// Who accepted a warning and why, as a diagnostic's `accepted` holds it.
fn accepted_by(accept: &MapAccept) -> serde_json::Value {
    let mut by = serde_json::json!({
        "by": if accept.part.is_some() { "part" } else { "scene" },
        "name": accept.name,
        "why": accept.why,
    });
    if let Some(rule) = &accept.rule {
        by["rule"] = rule.clone().into();
    }
    if let Some(part) = &accept.part {
        by["part"] = part.clone().into();
    }
    by
}

/// The engine refs of a warning of the reader's, as the scene names them.
fn scene_refs(refs: &[String]) -> Vec<String> {
    let named = refs.iter().map(|r| {
        let name = r.trim_start_matches('#');
        // A pin's ref is `<part>.pin.<pin>`, and a scene names it `<part>.<pin>`.
        match name.split_once(".pin.") {
            Some((part, pin)) => format!("{}.{pin}", part.replace("__", ".")),
            None => name.replace("__", "."),
        }
    });
    let mut named: Vec<String> = named.collect();
    named.dedup();
    named
}

/// The warnings the reader gives before a run that a test judges, a build problem or an orbe
/// limit such as `scene.shorted` or `scene.no_model`, as a session shows a warning, each marked
/// `accepted` when an `accept` entry covers it. `scene.no_supply` is left out, since the engine
/// raises it too.
fn read_warnings(netlist: &orbe_scene::Netlist) -> Vec<Diagnostic> {
    netlist
        .warnings
        .iter()
        .filter(|w| {
            let code = w.code.as_str();
            code != "scene.no_supply"
                && matches!(
                    Group::of(code),
                    Some(Group::BuildProblem | Group::OrbeLimit)
                )
        })
        .map(|w| {
            let refs = scene_refs(&w.refs);
            let mut json = serde_json::json!({
                "code": w.code.as_str(),
                "severity": "warning",
                "message": w.message,
                "refs": refs,
                "t_ms": null,
                "data": {},
            });
            if let Some(accept) = netlist.accept_of(w) {
                json["accepted"] = accepted_by(accept);
            }
            Diagnostic {
                code: w.code.as_str().to_string(),
                json,
                source: w.refs.join(" "),
            }
        })
        .collect()
}

/// Each thing a run of `netlist` simplifies where the maker's wiring reaches it, one sentence
/// each in scene names, as `open` counts them and a reading's note gives them. It needs no
/// session, so the build sheet lists them before any test. Empty when the engine refuses the
/// netlist, such as when the firmware is not built.
pub fn not_checked(netlist: &orbe_scene::Netlist) -> Vec<String> {
    let Ok(engine) = orbe_engine::netlist::parse_with(netlist.json.as_bytes(), &netlist.blobs)
    else {
        return Vec::new();
    };
    let coverage = orbe_engine::coverage::coverage(&engine);
    let names = pin_names(&netlist.refs);
    (not_checked_of(&coverage, &names).into_iter())
        .map(|n| n.message)
        .collect()
}

/// `coverage` as the session says it, with refs named by `names`.
fn not_checked_of(
    coverage: &[orbe_engine::coverage::Covered],
    names: &BTreeMap<String, String>,
) -> Vec<NotChecked> {
    (coverage.iter())
        .map(|covered| NotChecked {
            message: covered.message_in(&|r| scene_name(names, r)),
            affects: covered.refs().map(ToString::to_string).collect(),
            i2c: covered.kind == orbe_engine::coverage::Covering::I2cRecords,
            spi: matches!(
                covered.kind,
                orbe_engine::coverage::Covering::SpiRecords
                    | orbe_engine::coverage::Covering::IdleLoads
            ),
            bang: matches!(
                covered.kind,
                orbe_engine::coverage::Covering::BangRecords
                    | orbe_engine::coverage::Covering::BangIdleLoads
            ),
        })
        .collect()
}

/// One thing the run simplifies, as the session says it.
struct NotChecked {
    /// What it simplifies, in scene names.
    message: String,
    /// The engine refs, as text, whose readings it affects: nets and parts.
    affects: BTreeSet<String>,
    /// An I2C bus that runs as records, which affects a reading only while its I2C hardware
    /// drives the pins.
    i2c: bool,
    /// An SPI bus that runs as records, or a load on one, which affects a reading only while
    /// an SPI master's hardware drives the pins.
    spi: bool,
    /// A bit-banged bus that runs as records, or a load on one, which affects a reading only
    /// while its port drives its clock and data pins.
    bang: bool,
}

impl NotChecked {
    /// Whether it applies only once a bus runs as records.
    fn records(&self) -> bool {
        self.i2c || self.spi || self.bang
    }
}

/// Whether no operating maximum in `tops` on the same scene pin is under `top`'s.
fn lowest(tops: &[(String, f64)], top: &(String, f64)) -> bool {
    !tops.iter().any(|(pin, max)| *pin == top.0 && *max < top.1)
}

/// An engine ref by its scene name: a pin as [`pin_names`] names it, or as its scene part's
/// path and the pin, a net by its scene name, and a quantity after its engine path (keeping a
/// multi-body model's entry name, such as `u42.rn1.a.p`, so `accept` can name one entry).
fn scene_name(names: &BTreeMap<String, String>, r: &EngineRef) -> String {
    if let Some(scene) = names.get(&r.to_string()) {
        return scene.clone();
    }
    let part = |name: &Name| {
        names
            .get(&EngineRef::Part(name.clone()).to_string())
            .cloned()
            .unwrap_or_else(|| name.as_str().replace("__", "."))
    };
    match r {
        EngineRef::Net(net) => net.as_str().replace("__", "."),
        EngineRef::Part(name) => part(name),
        EngineRef::Pin(name, pin) | EngineRef::Logic(name, pin) => {
            format!("{}.{}", part(name), pin.as_str())
        }
        EngineRef::Quantity(name, quantity) => {
            format!("{}.{}", name.as_str().replace("__", "."), quantity.as_str())
        }
        EngineRef::World(quantity) => format!("world.{}", quantity.name()),
    }
}

/// Each pin of an engine part, as its ref text, with its scene part's pins on its net, such as
/// `nano.5V, nano.D10` for a pin inside a board when the scene wires D10 to 5V, or `led1.A`,
/// or else the pins of the part inside on its net, such as `nano.usb_serial.V3`. A pin with no
/// such pin on its net is left out. Each engine part, as its ref text, with its
/// scene path, such as `uno.usb`.
fn pin_names(refs: &RefMap) -> BTreeMap<String, String> {
    let mut names = BTreeMap::new();
    for (path, part) in &refs.parts {
        let top = path.split('.').next().unwrap_or(path);
        for engine in &part.engine {
            if let Ok(name) = Name::new(&engine.name) {
                names.insert(EngineRef::Part(name).to_string(), path.clone());
            }
            for (pin, net) in &engine.pins {
                let (Ok(part), Ok(pin)) = (Name::new(&engine.name), Name::new(pin)) else {
                    continue;
                };
                // A part of the scene names its own pin of that name on that net. A part inside
                // a board takes the board's pins on its net, or else its own part pins there, as
                // `accept` names them.
                let own = path == top
                    && refs.parts[top].pins.get(pin.as_str()) == Some(&Some(net.clone()));
                let pins_on = |at: &str| -> Vec<String> {
                    refs.parts[at]
                        .pins
                        .iter()
                        .filter(|(_, n)| n.as_deref() == Some(net.as_str()))
                        .map(|(p, _)| format!("{at}.{p}"))
                        .collect()
                };
                let on_net: Vec<String> = if own {
                    vec![format!("{top}.{}", pin.as_str())]
                } else {
                    let board = pins_on(top);
                    if board.is_empty() {
                        pins_on(path)
                    } else {
                        board
                    }
                };
                if !on_net.is_empty() {
                    names.insert(EngineRef::Pin(part, pin).to_string(), on_net.join(", "));
                }
            }
        }
    }
    names
}

/// The flat name of the one relay under `path`: its own engine part, or the only relay
/// inside it.
fn relay_engine(refs: &RefMap, path: &str) -> Option<String> {
    let part = refs.parts.get(path)?;
    if let Some(engine) = part.engine.iter().find(|engine| engine.kind == "relay") {
        return Some(engine.name.clone());
    }
    let mut found = None;
    for child in &part.children {
        let Some(name) = relay_engine(refs, &format!("{path}.{child}")) else {
            continue;
        };
        if found.is_some() {
            return None;
        }
        found = Some(name);
    }
    found
}

/// Each chip logic signal by the net its pin sits on, and the pin each is named by: the one
/// pin of the chip's top-level part on that net, such as `nano.D13`, else the chip's own pin,
/// such as `nano.mcu.PB5`. The scene's order and the other parts on the net play no part.
fn signals(engine: &Session, refs: &RefMap) -> (BTreeMap<String, usize>, Vec<String>) {
    let owners: BTreeMap<&str, (&str, &BTreeMap<String, String>)> = refs
        .parts
        .iter()
        .flat_map(|(path, p)| {
            p.engine
                .iter()
                .map(move |e| (e.name.as_str(), (path.as_str(), &e.pins)))
        })
        .collect();
    let mut by_net = BTreeMap::new();
    let mut names = Vec::new();
    for (k, signal) in engine.signals().iter().enumerate() {
        let found = match signal {
            EngineRef::Logic(part, pin) => owners.get(part.as_str()).and_then(|(path, pins)| {
                Some((*path, pin.as_str(), pins.get(pin.as_str())?.as_str()))
            }),
            _ => None,
        };
        let Some((path, pin, net)) = found else {
            names.push(signal.to_string());
            continue;
        };
        by_net.entry(net.to_string()).or_insert(k);
        let top = path.split('.').next().unwrap_or(path);
        let on_net: Vec<&String> = refs.parts[top]
            .pins
            .iter()
            .filter(|(_, n)| n.as_deref() == Some(net))
            .map(|(p, _)| p)
            .collect();
        names.push(match on_net.as_slice() {
            [one] => format!("{top}.{one}"),
            _ => format!("{path}.{pin}"),
        });
    }
    (by_net, names)
}

/// Each scene pin of a board whose net holds one engine pin, its chip's own, and no other scene
/// part's pin, a breadboard's hole aside.
fn unwired(engine: &Session, refs: &RefMap, view: &View, signal_pins: &[String]) -> Vec<Unwired> {
    let mut on_net: BTreeMap<&str, usize> = BTreeMap::new();
    for net in (refs.parts.values())
        .flat_map(|part| &part.engine)
        .flat_map(|engine| engine.pins.values())
    {
        *on_net.entry(net).or_default() += 1;
    }
    let holed = |top: &str| {
        (view.parts.get(&refs.parts[top].ty)).is_some_and(|data| !data.strips.is_empty())
    };
    let mut found = Vec::new();
    for (signal, name) in signal_pins.iter().enumerate() {
        let Some((top, pin)) = name.split_once('.') else {
            continue;
        };
        let Some(Some(net)) = refs.parts.get(top).and_then(|part| part.pins.get(pin)) else {
            continue;
        };
        let reached = refs.top.iter().any(|other| {
            other != top
                && !holed(other)
                && refs.parts[other].pins.values().flatten().any(|n| n == net)
        });
        // A part on the board that is not simulated counts too, such as the resistor from the
        // TX pin to the USB serial chip.
        let left_out = refs.parts.values().any(|p| p.left_out_on.contains(net));
        // A simulated part of the board's own counts, though its model may not use the pin.
        let on_board = refs.parts.iter().any(|(path, part)| {
            path.starts_with(&format!("{top}."))
                && !part.engine.is_empty()
                && !board(refs, path)
                && part.pins.values().flatten().any(|n| n == net)
        });
        if on_net.get(net.as_str()) == Some(&1)
            && !reached
            && !on_board
            && !left_out
            && board(refs, top)
            && engine.drove(signal).is_some()
        {
            found.push(Unwired {
                name: name.clone(),
                signal,
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// Each file of each catalog part, by its path under `parts/`, for a memory catalog.
    fn catalog(root: &Path) -> Vec<(String, Vec<u8>)> {
        let mut parts = Vec::new();
        for entry in std::fs::read_dir(root.join("parts")).unwrap() {
            let entry = entry.unwrap();
            if !entry.path().join("part.jsonc").is_file() {
                continue;
            }
            let id = entry.file_name().into_string().unwrap();
            for file in std::fs::read_dir(entry.path()).unwrap() {
                let file = file.unwrap();
                if file.path().is_file() {
                    let name = file.file_name().into_string().unwrap();
                    parts.push((format!("{id}/{name}"), std::fs::read(file.path()).unwrap()));
                }
            }
        }
        parts
    }

    /// A value for `param`, a required param of `card`: the first choice, a build of the Blocks for
    /// a firmware file, or a number inside its range. A part that takes a bootloader is an ESP32,
    /// whose files an ESP32-S3 does not run.
    fn required_value(card: &orbe_scene::Card, param: &orbe_scene::Param) -> String {
        if let Some(choices) = &param.choices {
            return serde_json::to_string(&choices[0].name).unwrap();
        }
        match (param.file.as_deref(), param.name.as_str()) {
            (Some("hex"), _) => return "\"build/button.ino.hex\"".into(),
            (Some(_), name) => {
                let esp32 = card.params.iter().any(|param| param.name == "bootloader");
                let build = if esp32 { "build/esp32" } else { "build" };
                return match name {
                    "bootloader" => format!("\"{build}/button.ino.bootloader.bin\""),
                    "partitions" => format!("\"{build}/button.ino.partitions.bin\""),
                    _ => format!("\"{build}/button.ino.bin\""),
                };
            }
            (None, _) => {}
        }
        if param.is_bool {
            return "false".into();
        }
        let number = |bound: &Option<orbe_scene::Literal>| match bound {
            Some(orbe_scene::Literal::Number(raw)) => Some(raw.parse::<f64>().unwrap()),
            _ => None,
        };
        let lo = number(&param.min).or_else(|| number(&param.above));
        let hi = number(&param.max).or_else(|| number(&param.below));
        let value = match (lo, hi) {
            (Some(lo), Some(hi)) => (lo + hi) / 2.0,
            (Some(lo), None) => lo + 1.0,
            (None, Some(hi)) => hi - 1.0,
            (None, None) => 1.0,
        };
        serde_json::to_string(&value.to_string()).unwrap()
    }

    /// A Block whose scene places every catalog part as `u<i>`, each with its required params
    /// and the `accept` entries `accepts` holds for it, as `(code, pin)`.
    fn every_part(accepts: &BTreeMap<String, BTreeSet<(String, String)>>) -> Files {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cards = orbe_scene::catalog_cards(&root.join("parts"));
        let mut parts = String::new();
        for (i, card) in cards.iter().enumerate() {
            let name = format!("u{i}");
            let mut fields = format!("\"type\": \"{}\"", card.name);
            for param in card.params.iter().filter(|param| param.required) {
                fields.push_str(&format!(
                    ", \"{}\": {}",
                    param.name,
                    required_value(card, param)
                ));
            }
            if let Some(entries) = accepts.get(&name) {
                let entries: Vec<String> = entries
                    .iter()
                    .map(|(code, pin)| {
                        format!("{{ \"warning\": \"{code}\", \"pin\": \"{pin}\", \"why\": \"x\" }}")
                    })
                    .collect();
                fields.push_str(&format!(", \"accept\": [{}]", entries.join(", ")));
            }
            parts.push_str(&format!("\"{name}\": {{ {fields} }}, "));
        }
        let ground = cards
            .iter()
            .position(|card| card.pins.iter().any(|pin| pin.name == "GND"))
            .expect("a catalog part has a GND pin");
        let scene =
            format!("{{ \"format\": 4, \"parts\": {{ {parts} }}, \"ground\": \"u{ground}.GND\" }}");
        let build = |block: &str, file: &str| {
            let to = if block == "esp32-button-led" {
                "build/esp32"
            } else {
                "build"
            };
            (
                format!("{to}/{file}"),
                std::fs::read(root.join("blocks").join(block).join("build").join(file)).unwrap(),
            )
        };
        Files::memory([
            (
                "block.jsonc".to_string(),
                std::fs::read(root.join("blocks/nano-button-led/block.jsonc")).unwrap(),
            ),
            ("scene.jsonc".to_string(), scene.into_bytes()),
            build("nano-button-led", "button.ino.hex"),
            build("devkitc-button-led", "button.ino.bin"),
            build("devkitc-button-led", "button.ino.partitions.bin"),
            build("esp32-button-led", "button.ino.bin"),
            build("esp32-button-led", "button.ino.partitions.bin"),
            build("esp32-button-led", "button.ino.bootloader.bin"),
        ])
        .with_catalog(catalog(&root))
    }

    /// Every warning a rating of a catalog part can raise is about a ref its code can be about,
    /// and the name the warning prints it by, written as an `accept` on its part, covers it. So a
    /// new rating, or a part that rates a new pin or quantity, that no `accept` could name fails
    /// here.
    #[test]
    fn every_rating_of_every_catalog_part_can_be_accepted_by_the_name_it_prints() {
        let scene = Path::new("scene.jsonc");
        let files = every_part(&BTreeMap::new());
        let netlist = orbe_scene::read(&files, scene).unwrap_or_else(|f| panic!("{f:#?}"));
        let parse = || {
            orbe_engine::netlist::parse_with(netlist.json.as_bytes(), &netlist.blobs)
                .expect("the reader's netlist parses")
        };
        let rated = orbe_engine::rated(parse()).unwrap_or_else(|d| panic!("{d:?}"));
        let names = pin_names(&netlist.refs);
        let quantities: BTreeSet<(&str, String)> = rated
            .iter()
            .filter(|(_, r)| matches!(r, EngineRef::Quantity(..)))
            .map(|(code, r)| (*code, r.to_string()))
            .collect();
        let read: BTreeSet<(&str, String)> = orbe_engine::rated_quantities(&parse())
            .iter()
            .map(|(code, r)| (*code, r.to_string()))
            .collect();
        assert_eq!(
            quantities, read,
            "the reader sees the quantities a session rates"
        );
        for code in ["rating.current", "rating.voltage"] {
            for pin in [true, false] {
                assert!(
                    rated
                        .iter()
                        .any(|(c, r)| *c == code && matches!(r, EngineRef::Pin(..)) == pin),
                    "the catalog rates {code} on a {}",
                    if pin { "pin" } else { "quantity" }
                );
            }
        }
        let mut accepts: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
        let mut wanted = Vec::new();
        for (code, r) in &rated {
            if orbe_engine::diagnostic::Subject::of(code).is_empty() {
                continue;
            }
            assert!(
                orbe_engine::diagnostic::Subject::names(code, r),
                "`{code}` on {r} is about a kind of ref no `accept` names"
            );
            let shown = scene_name(&names, r);
            let mut first = shown.split(", ").next().unwrap().to_string();
            // A warning about a part of the scene itself is named by any pin of it that reaches
            // the part.
            if !first.contains('.') {
                let part = &netlist.refs.parts[&first];
                let EngineRef::Part(name) = r else {
                    panic!("{r} prints as the part {first}");
                };
                let engine: BTreeSet<&String> = part
                    .engine
                    .iter()
                    .filter(|e| e.name == name.as_str())
                    .flat_map(|e| e.pins.values())
                    .collect();
                let pin = part
                    .pins
                    .iter()
                    .find(|(_, net)| net.as_ref().is_some_and(|net| engine.contains(net)))
                    .map(|(pin, _)| pin)
                    .expect("a rated part has a simulated pin");
                first = format!("{first}.{pin}");
            }
            let (part, pin) = first.split_once('.').expect("a rating is inside a part");
            accepts
                .entry(part.to_string())
                .or_default()
                .insert((code.to_string(), pin.to_string()));
            wanted.push((code.to_string(), r.to_string(), first));
        }
        assert!(wanted.len() > 100, "{}", wanted.len());
        let netlist = orbe_scene::read(&every_part(&accepts), scene).unwrap_or_else(|f| {
            panic!("an `accept` on the name a warning prints is refused: {f:#?}")
        });
        for (code, r, name) in wanted {
            assert!(
                netlist
                    .refs
                    .accepts
                    .iter()
                    .any(|accept| accept.warning == code
                        && accept.name == name
                        && accept.refs.contains(&r)),
                "`{code}` on {r}, printed as {name}, is not covered by an `accept` of {name}"
            );
        }
    }

    fn stopping_at_50ms() -> Live {
        let scene = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../blocks/nano-button-led/scene.jsonc");
        let netlist = orbe_scene::read(&Files::disk(), &scene).unwrap();
        let stop = format!("\"stop_ps\": {}", orbe_scene::STOP_PS);
        assert!(netlist.json.contains(&stop), "{}", netlist.json);
        let json = netlist.json.replace(&stop, "\"stop_ps\": 50000000000");
        let mut live = Live::new("t", Files::disk());
        live.open = Some(
            Open::new(
                &json,
                &netlist.blobs,
                netlist.refs,
                netlist.view,
                "scene.jsonc".into(),
                Files::disk(),
            )
            .unwrap_or_else(|f| panic!("{:?}", f.error)),
        );
        live
    }

    fn step(live: &mut Live, length: &str) -> Reply {
        let command = Command::parse(&format!("step {length}"), Path::new(""))
            .unwrap()
            .unwrap();
        live.run(&command)
    }

    #[test]
    fn a_step_that_lands_on_the_stop_succeeds_and_the_next_has_ended() {
        let mut live = stopping_at_50ms();
        let refused = step(&mut live, "60ms");
        assert_eq!(
            refused.error.unwrap().hint,
            "the session has 50ms left; step at most that"
        );
        assert_eq!(refused.t_ps, 0, "a refused step takes no time");

        let reply = step(&mut live, "50ms");
        assert!(reply.ok(), "{}", reply.text());
        assert_eq!((reply.t_ps, reply.state), (50_000_000_000, State::Stopped));
        let after = step(&mut live, "1ms");
        assert_eq!(after.error.unwrap().code, Code::Ended);
    }

    #[test]
    fn an_until_near_the_stop_meets_at_once_or_ends_at_the_stop() {
        let mut live = stopping_at_50ms();
        assert!(step(&mut live, "45ms").ok());
        let held = step(&mut live, "--until @led1 off");
        assert!(held.ok(), "{}", held.text());
        assert_eq!(
            held.t_ps, 45_000_000_000,
            "a condition that holds takes no time"
        );

        let reached = step(&mut live, "--until @led1 lit --timeout 10ms");
        let error = reached.error.as_ref().unwrap();
        assert_eq!(error.code, Code::Ended, "{}", reached.text());
        assert_eq!(
            error.message,
            "the session reached its stop before the condition held"
        );
        assert_eq!(
            (reached.t_ps, reached.state),
            (50_000_000_000, State::Stopped)
        );
    }

    #[test]
    fn an_until_at_the_stop_reads_its_condition_there() {
        let mut live = stopping_at_50ms();
        assert!(step(&mut live, "50ms").ok());
        let held = step(&mut live, "--until @led1 off --timeout 0s");
        assert!(held.ok(), "{}", held.text());
        assert_eq!(
            held.text(),
            "\
t=50ms (from 50ms), @led1 off at 50ms
  brightness led1 off 307 nA over 20ms"
        );

        let unmet = step(&mut live, "--until @led1 lit");
        assert_eq!(unmet.error.as_ref().unwrap().code, Code::Ended);
        let actual = unmet.check().unwrap().actual.as_str();
        assert!(actual.starts_with("led1 off, i="), "{}", unmet.text());
    }
}
