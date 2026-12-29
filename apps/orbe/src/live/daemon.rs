//! `orbe daemon --session <name>`, the session's process. One thread owns the `Live` and runs
//! commands in the order they arrive on one channel, and writes each reply itself, so every
//! command it took is answered before it exits. Each connection carries one request. A client
//! that hangs up cancels the command it sent. A `close` from another connection stops a
//! running `step` before that `close` runs, and that step's reply says the session was closed.
//!
//! Viewers' commands, their comings and goings, and `play`'s ticks reach the same thread on the
//! same channel, so a viewer's `press` runs between two commands or two ticks, never inside a
//! `step`, and nothing needs a lock. A tick that takes longer than its 16 ms is broken off, and
//! what queued meanwhile runs before the rest of it.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::ops::ControlFlow;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use orbe_session::viewer::{self as messages, Feed, Hands, PortText, TICK};
use orbe_session::{
    Code, Command, Data, Error, Files, Live, NetworkLines, Pace, Reply, STEP_BUDGET, Sample,
    StepTimeoutHint, below_real_time, test_step_budget,
};
use orbe_session::{EXIT_IO as IO, EXIT_LOST as LOST};
use serde_json::Value;

use super::chip_time;
use super::film::Film;
use super::gestures::Gestures;
use super::page::Page;
use super::place::{Name, Place, project_folder};
use super::tested::Tested;
use super::viewer::{self, Models, Out, Viewer};
use super::{Ask, Request, card, read_line};
use crate::render::{Render, RenderLabels, RenderPieces, RenderView};
use crate::stall::{Look, Seams, Watch, Why};

/// The process ends after this long with no command, unless a page is open and it plays.
const IDLE: Duration = Duration::from_secs(60 * 60);

/// Once a page was open and the last one closed, the process ends this long after that or
/// after the last command, whichever is later, playing or not.
const LEFT: Duration = Duration::from_secs(10 * 60);

/// A process with no scene open ends this long after it starts listening, however many
/// commands reach it, so one that no `open` reached does not wait out the hour.
const UNOPENED: Duration = Duration::from_secs(5);

/// How often a process with no scene, past `UNOPENED`, looks again for a request still being read.
const RECHECK: Duration = Duration::from_millis(20);

/// How long a reply waits for a client that does not read it.
const WRITE: Duration = Duration::from_secs(5);

/// How long the ending process waits for its viewers to take their close.
const FAREWELL: Duration = Duration::from_secs(1);

/// How long a `step` or a `play` tick may go without finishing a 1 ms slice before the process
/// ends as stuck. A scene that plays at a thousandth of real time still finishes a slice a
/// second, and a client waits 30 s for the answer to `pause` or `get`, so a stuck engine
/// ends the process inside that wait and the client reads why, not a time-out. A run the machine
/// starved goes on until it has worked this long of processor time, as [`crate::stall`] says,
/// and the log says so once.
const STALL: Duration = Duration::from_secs(20);

/// How long a `step` or a `play` tick that a `close` waits on may go without finishing a slice
/// before the process ends. A running step stops at its next slice once it reads `close`, and a
/// tick at its first slice past 16 ms, so one that has finished none for this long never will, and
/// the session was to end anyway.
const CLOSE_STALL: Duration = Duration::from_secs(2);

/// A request, or why it did not read as one, with the connection its reply goes back on.
pub(super) struct Job {
    request: Result<Request, Error>,
    hung_up: Arc<AtomicBool>,
    client: UnixStream,
}

/// What the main thread waits for: a command, a viewer, a changed test result, or the end of
/// the time a process with no scene open may wait for one.
pub(super) enum Event {
    Job(Box<Job>),
    Viewer(Viewer),
    /// A `tested` message, with the number of the look it is from.
    Tested(u64, Arc<str>),
    Unopened,
    /// Queued as a tick ends or is broken off. Its turn comes once every command that queued
    /// before it has run.
    Caught,
}

/// The session's `Live`, the open scene's real path with the folder `open` ran in, so a client
/// in another folder sees the scene's path from there, and the viewers that watch it.
struct Held {
    name: Name,
    live: Live,
    scene: Option<(PathBuf, PathBuf)>,
    watchers: Watchers,
    /// What each viewer's hand holds.
    hands: Hands,
    /// What they do, for the project's log.
    gestures: Gestures,
    /// The page's URL, once a client asked and that started the listener.
    url: Option<String>,
    models: Models,
    /// What the last `orbe test` run says of the open scene, while a viewer watches.
    tested: Tested,
    events: Sender<Event>,
    /// While `play` runs: when the last tick began.
    ticked: Option<Instant>,
    /// While `play` runs: how far it has got, so a `pause` tells how fast it ran.
    played: Option<PlayClock>,
    /// Set when a connection reads `close`, so the `step` already running stops. Cleared when
    /// that `close` itself runs, which is after the step has returned.
    closing: Arc<AtomicBool>,
    /// Armed while a `step` or a tick runs, and told of each slice it finishes.
    watch: Watch,
    /// What a debug build's tests make of each slice.
    seams: Seams,
    /// Where the open scene's real path is kept, for `close --all`.
    scene_file: PathBuf,
    /// What `step --out` filmed last, so the next step to the same file goes on with it.
    film: Option<Film>,
}

/// When `play` began and the session's time then, and when the last tick began and the time
/// it reached, or its last part when it was broken off. A tick runs the wall time since the one
/// before, so the two spans are equal when the engine keeps up.
struct PlayClock {
    began: Instant,
    from_ps: u64,
    last: Option<(Instant, u64)>,
}

impl PlayClock {
    /// Simulated time over wall time from `play` to the last tick, when below real time.
    fn pace(&self) -> Option<f64> {
        let (at, t_ps) = self.last?;
        below_real_time(
            t_ps.saturating_sub(self.from_ps),
            at.duration_since(self.began),
        )
    }
}

/// The viewers, and the feed of messages they were sent.
#[derive(Default)]
struct Watchers {
    viewers: BTreeMap<u64, Sender<Out>>,
    feed: Feed,
    sent_at: Option<Instant>,
}

impl Watchers {
    fn send(&mut self, out: impl Fn() -> Out) {
        self.viewers.retain(|_, viewer| viewer.send(out()).is_ok());
    }

    /// Sends each viewer every message, a frame as the latest frame.
    fn send_all(&mut self, messages: Vec<Value>) {
        for message in messages {
            let text: Arc<str> = message.to_string().into();
            if message["type"] == "frame" {
                self.sent_at = Some(wall());
                self.send(|| Out::Frame(Arc::clone(&text)));
            } else {
                self.send(|| Out::Text(Arc::clone(&text)));
            }
        }
    }

    /// Sends a frame of `sample` when it shows something new, including serial text and
    /// network lines since the previous frame.
    fn frame(
        &mut self,
        sample: Sample,
        serial: &[PortText<'_>],
        network: &NetworkLines,
        pace: Option<Pace>,
    ) {
        if self.viewers.is_empty() {
            return;
        }
        let frames = self.feed.burst(sample, serial, network, pace);
        self.send_all(frames);
    }

    /// Whether a running `step` owes the viewers a frame.
    fn due(&self) -> bool {
        !self.viewers.is_empty()
            && self
                .sent_at
                .is_none_or(|at| wall().duration_since(at) >= TICK)
    }
}

/// A step `close` stopped says the session was closed. The client turns the hint into the
/// `orbe open` for this folder. A hang-up keeps the hint that the session still stands.
fn say_session_closed(reply: &mut Reply) {
    let Some(error) = &mut reply.error else {
        return;
    };
    if error.code != Code::Cancelled {
        return;
    }
    let Some(at) = error.message.strip_prefix("the step was cancelled at ") else {
        return;
    };
    let at = at.to_string();
    error.message = format!("the session was closed at {at}");
    error.hint = "run `open` to start it again".into();
}

impl Held {
    fn run(&mut self, job: &Job) -> Reply {
        if matches!(
            &job.request,
            Ok(Request {
                ask: Ask::Run(Ok(Command::Close)),
                ..
            })
        ) {
            self.closing.store(false, Ordering::Relaxed);
        }
        if job.hung_up.load(Ordering::Relaxed) {
            return self.live.refuse(Error::new(
                Code::Cancelled,
                "the command was cancelled before it ran",
                "the session did not change",
            ));
        }
        let (cwd, command, stop, step_budget) = match &job.request {
            Ok(Request {
                ask: Ask::Show { page },
                ..
            }) => return self.show(page.as_deref()),
            Ok(Request {
                ask: Ask::Render(render),
                ..
            }) => return self.render(render),
            Ok(Request {
                cwd,
                ask: Ask::Run(Ok(command)) | Ask::Out { command, .. },
                stop,
                step_budget,
                ..
            }) => (
                Path::new(cwd),
                command,
                stop.as_deref(),
                step_budget.as_deref(),
            ),
            Ok(Request {
                ask: Ask::Run(Err(error)),
                ..
            })
            | Err(error) => return self.live.refuse(error.clone()),
        };
        if let Command::Open(_) = command {
            if let Err(error) = std::env::set_current_dir(cwd) {
                return self.live.refuse(Error::new(
                    Code::IoError,
                    format!("cannot open from {}: {error}", cwd.display()),
                    "run `orbe open` from a folder that exists",
                ));
            }
            match test_stop(stop) {
                Ok(stop) => self.live.stop_at(stop),
                Err(error) => return self.live.refuse(error),
            }
        }
        let mut film = match &job.request {
            Ok(Request {
                ask:
                    Ask::Out {
                        command: Command::Step(_),
                        out,
                        screen,
                    },
                ..
            }) => match Film::to(&mut self.film, &self.live, cwd, out, screen.as_deref()) {
                Ok(film) => Some((film, out)),
                Err(error) => return self.live.refuse(error),
            },
            _ => None,
        };
        let closing = Arc::clone(&self.closing);
        let watchers = &mut self.watchers;
        let mut closed = false;
        let budget = test_step_budget(step_budget, STEP_BUDGET);
        let stepping = matches!(command, Command::Step(_));
        let from_ps = self.live.report(Data::None).t_ps;
        let started = wall();
        if stepping {
            self.watch.arm("a step", from_ps);
        }
        let chip_time = stepping && matches!(&job.request, Ok(request) if request.chip_time);
        if chip_time {
            self.live.look_at_chips(chip_time::EVERY_PS);
        }
        let played = match command {
            Command::Pause => self.played.as_ref().and_then(PlayClock::pace),
            _ => None,
        };
        let (watch, seams) = (&self.watch, self.seams);
        let mut reply = self.live.run_with_budget(
            command,
            budget,
            StepTimeoutHint::Session,
            &mut |progress, _elapsed| {
                seams.work();
                watch.beat(progress.t_ps());
                seams.hang(progress.t_ps(), true);
                if watchers.due()
                    && let Some(sample) = progress.sample()
                {
                    watchers.frame(sample, &progress.serial(), &progress.network(), None);
                }
                if let Some((film, _)) = &mut film {
                    film.see(progress.t_ps(), |panels| progress.glass(panels));
                }
                // `close` ends the session. A hang-up leaves it where the step stopped.
                if closing.load(Ordering::Relaxed) {
                    closed = true;
                    ControlFlow::Break(())
                } else if job.hung_up.load(Ordering::Relaxed) {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            },
        );
        if let Ok(Request {
            ask: Ask::Out { out, .. },
            ..
        }) = &job.request
            && reply.ok()
            && let Some(taken) = self.live.taken(&reply.data)
        {
            let stopped =
                || self.closing.load(Ordering::Relaxed) || job.hung_up.load(Ordering::Relaxed);
            let wrote = taken.and_then(|taken| card::save(&taken, cwd, out, &stopped));
            return match wrote {
                Ok(data) => self.live.report(data),
                Err(error) => self.live.refuse(error),
            };
        }
        if let Some((_, scene)) = &self.scene
            && chip_time
        {
            reply.chip_time = Some(chip_time::end(&mut self.live, scene));
        }
        if let Some((mut film, out)) = film {
            // A refused step ran nothing, and leaves the file as it is.
            if reply.ok() || reply.t_ps > from_ps {
                match film.write(reply.t_ps, out) {
                    Ok(wrote) => reply.film = Some(wrote),
                    Err(error) => reply.error = reply.error.or(Some(error)),
                }
            }
            self.film = Some(film);
        }
        self.hands.ran(command, &reply);
        if stepping {
            self.watch.disarm();
            if reply.ok() {
                reply.pace = below_real_time(
                    reply.t_ps.saturating_sub(from_ps),
                    wall().duration_since(started),
                );
            }
        }
        if let Data::Paced { playing: false, .. } = reply.data {
            reply.pace = played;
        }
        if closed {
            say_session_closed(&mut reply);
        }
        match (command, &mut reply.data) {
            (Command::Open(scene), Data::Opened { .. }) => {
                self.scene = scene
                    .canonicalize()
                    .ok()
                    .map(|real| (cwd.to_path_buf(), real));
                if let Some((_, real)) = &self.scene {
                    self.live.reopen = Some(reopen(&self.name, real));
                    let _ = std::fs::write(&self.scene_file, format!("{}\n", real.display()));
                    let project = format!("{}\n", project_folder(cwd).display());
                    let _ = std::fs::write(self.scene_file.with_file_name("project"), project);
                }
            }
            (Command::Close, Data::Closed { .. }) => self.scene = None,
            (_, Data::Snapshot(snapshot)) => {
                if let Some((opened_in, real)) = &self.scene
                    && opened_in != cwd
                {
                    snapshot.scene = relative(cwd, real).display().to_string();
                }
            }
            _ => {}
        }
        reply
    }

    /// `render`: a picture of the layout as the session shows it now, written where the client
    /// asked.
    fn render(&mut self, ask: &Render) -> Reply {
        let mut messages = Feed::default().join(&self.live).into_iter();
        let Some(scene) = messages.next() else {
            return self
                .live
                .refuse(Error::new(Code::NoSession, "no scene is open", ""));
        };
        let frame = messages.next().unwrap_or(Value::Null);
        let models = self.live.models();
        let pins = match ask.labels {
            RenderLabels::Pins => self.live.wire_pins(),
            _ => BTreeMap::new(),
        };
        let options = orbe_render::Options {
            view: match ask.view {
                RenderView::Iso => orbe_render::View::Iso,
                RenderView::Top => orbe_render::View::Top,
                RenderView::Front => orbe_render::View::Front,
            },
            focus: ask.focus.clone(),
            labels: match ask.labels {
                RenderLabels::Parts => orbe_render::Labels::Parts,
                RenderLabels::Holes => orbe_render::Labels::Holes,
                RenderLabels::Pins => orbe_render::Labels::Pins,
                RenderLabels::None => orbe_render::Labels::None,
            },
            pieces: match ask.pieces {
                RenderPieces::See => orbe_render::Pieces::See,
                RenderPieces::Solid => orbe_render::Pieces::Solid,
                RenderPieces::Hide => orbe_render::Pieces::Hide,
                RenderPieces::Cut => orbe_render::Pieces::Cut,
            },
            width: ask.width,
            height: ask.height,
            card: ask.card,
            threads: render_threads(),
        };
        let input = orbe_render::Input {
            scene: &scene,
            frame: &frame,
            models: &models,
            pins: &pins,
        };
        let picture = match orbe_render::render(&input, &options) {
            Ok(picture) => picture,
            Err(message) => {
                let code = if ask.focus.is_some() && message.starts_with("no part") {
                    Code::UnknownRef
                } else {
                    Code::Usage
                };
                return self.live.refuse(Error::new(code, message, ""));
            }
        };
        if let Err(error) = std::fs::write(&ask.out, &picture.png) {
            return self.live.refuse(Error::new(
                Code::IoError,
                format!("cannot write `{}`: {error}", ask.shown),
                "",
            ));
        }
        self.live.report(Data::Rendered {
            file: ask.shown.clone(),
            width: picture.width,
            height: picture.height,
            view: picture.camera["view"].as_str().unwrap_or("").to_string(),
            camera: picture.camera,
            notes: picture.notes,
        })
    }

    /// Starts the listener on the first call, and gives the page's URL.
    fn show(&mut self, page: Option<&Path>) -> Reply {
        if !self.live.is_open() {
            return self
                .live
                .refuse(Error::new(Code::NoSession, "no scene is open", ""));
        }
        let viewers = self.watchers.viewers.len();
        if let Some(url) = &self.url {
            return self.live.report(Data::Viewer {
                url: url.clone(),
                viewers,
            });
        }
        let page = match Page::find(page) {
            Ok(page) => page,
            Err(error) => return self.live.refuse(error),
        };
        match viewer::start(page, Arc::clone(&self.models), self.events.clone()) {
            Ok(url) => {
                self.url = Some(url.clone());
                self.live.report(Data::Viewer { url, viewers })
            }
            Err(error) => self.live.refuse(Error::new(
                Code::IoError,
                format!("cannot listen for viewers on 127.0.0.1: {error}"),
                "",
            )),
        }
    }

    /// What follows a command that ran, from a client or a viewer: the models a new scene
    /// names, the play clock started or stopped, and what the viewers see of it.
    fn after(&mut self, reply: &Reply) {
        if let Data::Opened { .. } = reply.data {
            self.models_from_scene();
            self.gestures.left(None);
            self.film = None;
        }
        self.ticked = match (self.live.playing(), self.ticked) {
            (true, None) => Some(wall()),
            (true, ticked) => ticked,
            (false, _) => None,
        };
        self.played = match (self.ticked, self.played.take()) {
            (Some(_), Some(clock)) => Some(clock),
            (Some(began), None) => Some(PlayClock {
                began,
                from_ps: reply.t_ps,
                last: None,
            }),
            (None, _) => None,
        };
        if !self.watchers.viewers.is_empty() {
            let after = self.watchers.feed.after(&self.live, reply);
            self.watchers.send_all(after);
            if let Data::Opened { .. } = reply.data {
                self.look_at_tests();
            }
        }
    }

    /// Asks for the open scene's test result while a viewer watches, and for nothing otherwise.
    fn look_at_tests(&mut self) {
        let watched = !self.watchers.viewers.is_empty();
        let scene = self.scene.as_ref().filter(|_| watched);
        self.tested
            .look_at(scene.map(|(_, real)| real.clone()), &self.events);
    }

    fn frame(&mut self, pace: Option<Pace>) {
        let Held { live, watchers, .. } = self;
        if watchers.viewers.is_empty() {
            return;
        }
        if let Some(sample) = live.sample() {
            watchers.frame(sample, &live.serial(), &live.network(), pace);
        }
    }

    /// The part models the scene message names, each read from the folder of the open scene's
    /// project, which a scene in a subfolder has above it.
    fn models_from_scene(&mut self) {
        let folder = self.scene.as_ref().and_then(|(_, real)| real.parent());
        let root = folder.map(|folder| orbe_scene::scene_root(&Files::disk(), folder));
        let mut models = self.models.lock().unwrap();
        models.clear();
        let Some(root) = root else { return };
        for url in self.live.model_urls() {
            models.insert(url.to_string(), root.clone());
        }
    }

    /// One `play` tick, the wall time since the last, or the rest of one. A call that has run for
    /// [`TICK`] breaks the tick off at the end of its slice, so a command that waits runs before
    /// the next call goes on with it. The tick's frame comes at its end. Before that only a switch
    /// that moved sends one.
    fn tick(&mut self) {
        let Some(ticked) = self.ticked else { return };
        let now = wall();
        // The time a broken-off tick takes counts for the tick after it, from where this one began.
        let began = if self.live.mid_tick() { ticked } else { now };
        let t_ps = self.live.report(Data::None).t_ps;
        let (watch, seams) = (&self.watch, self.seams);
        watch.arm("`play`", t_ps);
        seams.hang(t_ps, true);
        let pace = self
            .live
            .tick_with(began.duration_since(ticked), &mut |progress| {
                seams.work();
                watch.beat(progress.t_ps());
                seams.hang(progress.t_ps(), true);
                if wall().duration_since(now) < TICK {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                }
            });
        watch.disarm();
        self.ticked = self.live.playing().then_some(began);
        let mid_tick = self.live.mid_tick();
        // The first part of a tick alone has not run the wall time it is for.
        if let Some(clock) = &mut self.played
            && !(mid_tick && began == now)
        {
            clock.last = Some((now, self.live.report(Data::None).t_ps));
        }
        if mid_tick {
            if !self.watchers.viewers.is_empty() {
                let moved = self.watchers.feed.moved(&self.live);
                self.watchers.send_all(moved);
            }
            return;
        }
        self.frame(pace);
    }

    /// When the next tick is due, while `play` runs. The rest of one broken off is due at once.
    fn next_tick(&self) -> Option<Instant> {
        self.ticked.map(|at| at + TICK)
    }

    fn viewer(&mut self, event: Viewer) {
        match event {
            Viewer::Joined(id, out) => {
                // A page that joins starts every LED's mean over, so it joins between two ticks.
                while self.live.mid_tick() {
                    self.tick();
                }
                let (scene, frame): (Vec<Value>, Vec<Value>) = self
                    .watchers
                    .feed
                    .join(&self.live)
                    .into_iter()
                    .partition(|message| message["type"] == "scene");
                for message in scene {
                    let _ = out.send(Out::Text(message.to_string().into()));
                }
                if let Some(tested) = &self.tested.message {
                    let _ = out.send(Out::Text(Arc::clone(tested)));
                }
                let first = self.watchers.viewers.is_empty();
                self.watchers.viewers.insert(id, out);
                self.watchers.send_all(frame);
                if first {
                    self.look_at_tests();
                }
            }
            Viewer::Command(id, text) => {
                let (reply, message) = self.hands.answer(&mut self.live, id, &text);
                if let Some((_, scene)) = &self.scene {
                    self.gestures.saw(id, scene, &text, &reply);
                }
                if let Some(viewer) = self.watchers.viewers.get(&id) {
                    let _ = viewer.send(Out::Text(message.to_string().into()));
                }
                self.after(&reply);
            }
            Viewer::Left(id) => {
                self.watchers.viewers.remove(&id);
                self.gestures.left(Some(id));
                for reply in self.hands.left(&mut self.live, id) {
                    self.after(&reply);
                }
                if self.watchers.viewers.is_empty() {
                    self.look_at_tests();
                }
            }
        }
    }

    /// Tells each viewer why the session ended, closes it, and waits a moment for them all.
    fn farewell(&mut self, why: &str) {
        let last: Arc<str> = messages::closed(why).to_string().into();
        let (done, heard) = mpsc::channel();
        let count = self.watchers.viewers.len();
        self.watchers
            .send(|| Out::Close(Arc::clone(&last), done.clone()));
        let until = wall() + FAREWELL;
        for _ in 0..count {
            let left = until.saturating_duration_since(wall());
            if heard.recv_timeout(left).is_err() {
                break;
            }
        }
    }
}

impl Job {
    fn answer(self, reply: &Reply) {
        let mut wire = serde_json::to_string(reply).expect("a reply serializes");
        wire.push('\n');
        let _ = self.client.set_write_timeout(Some(WRITE));
        let _ = (&self.client).write_all(wire.as_bytes());
        let _ = self.client.shutdown(std::net::Shutdown::Both);
    }
}

/// Runs the session. The process holds `<name>/lock` until it exits, writes its pid, and logs
/// to `<name>/log`. A panic writes `<name>/<pid>.crashed`. A second start that finds the lock
/// held leaves this process to serve. On the way out the socket, pid, log, version and lock
/// go; a crash file stays.
pub fn run(name: &Name) -> ExitCode {
    let place = match Place::find() {
        Ok(place) => place,
        Err((message, hint)) => {
            eprintln!("error[io_error]: {message}\n  hint: {hint}");
            return ExitCode::from(IO);
        }
    };
    if let Err((message, hint)) = place.ensure(name) {
        eprintln!("error[io_error]: {message}\n  hint: {hint}");
        return ExitCode::from(IO);
    }
    let lock_path = place.lock(name);
    let lock = match lock_session(&lock_path) {
        Ok(lock) => lock,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => return ExitCode::from(LOST),
        Err(error) => {
            eprintln!(
                "error[io_error]: cannot lock {}: {error}",
                lock_path.display()
            );
            return ExitCode::from(IO);
        }
    };
    let log_path = place.log(name);
    let log = match open_log(&log_path) {
        Ok(log) => log,
        Err((message, hint)) => {
            eprintln!("error[io_error]: {message}\n  hint: {hint}");
            return ExitCode::from(IO);
        }
    };
    let pid = std::process::id();
    let pid_path = place.pid(name);
    if let Err(error) = std::fs::write(&pid_path, format!("{pid}\n")) {
        eprintln!(
            "error[io_error]: cannot write {}: {error}",
            pid_path.display()
        );
        return ExitCode::from(IO);
    }
    if let Err(error) = rustix::stdio::dup2_stderr(log.as_fd()) {
        eprintln!("error[io_error]: cannot open the log: {error}");
        return ExitCode::from(IO);
    }
    drop(log);
    install_crash_hook(place.crashed(name, pid), log_path.clone());
    #[cfg(target_os = "linux")]
    leave_scope(pid);

    let socket = match place.socket(name) {
        Ok(socket) => socket,
        Err((message, hint)) => {
            eprintln!("error[io_error]: {message}\n  hint: {hint}");
            return ExitCode::from(IO);
        }
    };
    #[cfg(debug_assertions)]
    if let Some(delay) = test_duration("ORBE_TEST_START_DELAY") {
        thread::sleep(delay);
    }
    let listener = match bind(&socket) {
        Ok(listener) => listener,
        Err(error) => {
            let lost = error.kind() == io::ErrorKind::AddrInUse;
            eprintln!(
                "error[io_error]: cannot listen at {}: {error}",
                socket.display()
            );
            return ExitCode::from(if lost { LOST } else { IO });
        }
    };
    let version = place.version(name);
    if let Err(error) = std::fs::write(&version, format!("{}\n", env!("CARGO_PKG_VERSION"))) {
        let _ = std::fs::remove_file(&socket);
        eprintln!(
            "error[io_error]: cannot write {}: {error}",
            version.display()
        );
        return ExitCode::from(IO);
    }
    let bound = inode(&socket);
    let version_inode = inode(&version);
    let log_inode = inode(&log_path);
    let pid_inode = inode(&pid_path);
    #[cfg(debug_assertions)]
    let idle = test_duration("ORBE_TEST_IDLE_TIMEOUT").unwrap_or(IDLE);
    #[cfg(not(debug_assertions))]
    let idle = IDLE;
    #[cfg(debug_assertions)]
    let left = test_duration("ORBE_TEST_LEFT_TIMEOUT").unwrap_or(LEFT);
    #[cfg(not(debug_assertions))]
    let left = LEFT;
    #[cfg(debug_assertions)]
    let stall = test_duration("ORBE_TEST_STALL").unwrap_or(STALL);
    #[cfg(not(debug_assertions))]
    let stall = STALL;
    let closing = Arc::new(AtomicBool::new(false));
    let asked_to_close = Arc::clone(&closing);
    let stuck_name = name.to_string();
    let starved_name = name.to_string();
    let watch = Watch::start(
        move |stalled| {
            if asked_to_close.load(Ordering::Relaxed) && stalled.quiet >= CLOSE_STALL.min(stall) {
                Look::End(Why::Closed)
            } else {
                stalled.judge(stalled.quiet >= stall, stall)
            }
        },
        // The log is the process's stderr. A client that waits past its time reads this line.
        move |stalled| {
            eprintln!(
                "session `{starved_name}` waits for the processor: {} {}; it goes on, and is stuck once it works {} s of processor time on this slice",
                stalled.run_text(),
                stalled.starved_text(),
                stall.as_secs(),
            );
        },
        move |stalled, why| {
            // The crash hook keeps this text and the log as `<pid>.crashed`, ends the process,
            // and the client waiting on it says the session ended before it answered.
            if why == Why::Closed {
                panic!(
                    "session `{stuck_name}` was closed while {} {}",
                    stalled.run_text(),
                    stalled.stuck_text(),
                )
            }
            panic!(
                "session `{stuck_name}` is stuck: {} {}, so it could not stop, pause or answer. This is an orbe bug; report it with the scene and its firmware",
                stalled.run_text(),
                stalled.stuck_text(),
            )
        },
    );
    let (events, queue) = mpsc::channel();
    let reading = Arc::new(AtomicUsize::new(0));
    let timer = unopened_timer(events.clone(), UNOPENED.min(idle), Arc::clone(&reading));
    let mut held = Held {
        name: name.clone(),
        live: Live::new(name.as_str(), Files::disk()),
        scene: None,
        watchers: Watchers::default(),
        hands: Hands::default(),
        gestures: Gestures::default(),
        url: None,
        models: Arc::new(Mutex::new(BTreeMap::new())),
        tested: Tested::default(),
        events: events.clone(),
        ticked: None,
        played: None,
        closing: Arc::clone(&closing),
        watch,
        seams: Seams::from_env(),
        scene_file: place.scene(name),
        film: None,
    };
    thread::spawn(move || accept(listener, &events, &reading, &closing));
    let (why, unanswered) = serve(&mut held, &queue, idle, left, timer);
    // Before `close` answers, so the next command reads them.
    held.gestures.left(None);
    if bound.is_some() && inode(&socket) == bound {
        let _ = std::fs::remove_file(&socket);
    }
    if version_inode.is_some() && inode(&version) == version_inode {
        let _ = std::fs::remove_file(&version);
    }
    if log_inode.is_some() && inode(&log_path) == log_inode {
        let _ = std::fs::remove_file(&log_path);
    }
    if pid_inode.is_some() && inode(&pid_path) == pid_inode {
        let _ = std::fs::remove_file(&pid_path);
    }
    let _ = std::fs::remove_file(&held.scene_file);
    let _ = std::fs::remove_file(place.project(name));
    if let Some((job, reply)) = unanswered {
        job.answer(&reply);
    }
    held.farewell(why);
    let ending = held.live.refuse(Error::new(
        Code::NoSession,
        format!("session `{name}` has ended"),
        "",
    ));
    while let Ok(event) = queue.try_recv() {
        if let Event::Job(job) = event {
            job.answer(&ending);
        }
    }
    let _ = std::fs::remove_file(&lock_path);
    drop(lock);
    remove_state_if_empty(&place.state(name));
    ExitCode::SUCCESS
}

/// Moves this process into a systemd scope of its own. An app can run each agent in a scope,
/// and systemd ends everything in it when the agent stops. The page outlives the agent, so
/// `orbe close` and the waits above are what end a session. Where no user systemd answers,
/// as in a container, the process stays where it started. So it does where the bus takes the
/// call and never answers: `open` waits at most [`MOVE`] for this. The move follows the answer
/// by a few ms, and a process that ended before it would leave its scope behind, so this waits
/// for the move itself.
#[cfg(target_os = "linux")]
fn leave_scope(pid: u32) {
    use std::process::{Child, Command, Stdio};
    const MANAGER: &str = "org.freedesktop.systemd1";
    let scope = format!("orbe-{pid}.scope");
    let Ok(mut asked) = Command::new("busctl")
        .args(["--user", "--timeout=1", "call", MANAGER])
        .args(["/org/freedesktop/systemd1", &format!("{MANAGER}.Manager")])
        .args(["StartTransientUnit", "ssa(sv)a(sa(sv))"])
        .args([&scope, "fail", "2"])
        .args(["PIDs", "au", "1", &pid.to_string()])
        .args(["CollectMode", "s", "inactive-or-failed", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let moved = || std::fs::read_to_string("/proc/self/cgroup").is_ok_and(|at| at.contains(&scope));
    let refused = |asked: &mut Child| match asked.try_wait() {
        Ok(status) => status.is_some_and(|status| !status.success()),
        Err(_) => true,
    };
    let until = wall() + MOVE;
    while !moved() && !refused(&mut asked) && wall() < until {
        thread::sleep(Duration::from_millis(1));
    }
    let _ = asked.kill();
    let _ = asked.wait();
}

/// The longest a start waits for its move into a scope, which takes some 20 ms.
#[cfg(target_os = "linux")]
const MOVE: Duration = Duration::from_millis(250);

/// Exclusive hold of the session, for as long as `lock` is open. A lock another process holds
/// is [`io::ErrorKind::WouldBlock`].
fn lock_session(path: &Path) -> io::Result<OwnedFd> {
    use rustix::fs::{FlockOperation, Mode, OFlags};
    let flags = OFlags::RDWR | OFlags::CREATE | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    let fd = rustix::fs::open(path, flags, Mode::RUSR | Mode::WUSR).map_err(io::Error::from)?;
    match rustix::fs::flock(&fd, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(fd),
        Err(rustix::io::Errno::WOULDBLOCK) => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "the session lock is held",
        )),
        Err(errno) => Err(io::Error::from(errno)),
    }
}

/// Whether a process holds the session lock at `path`.
pub(super) fn locked(path: &Path) -> bool {
    path.exists()
        && lock_session(path).is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock)
}

/// The session log, created or truncated, and never a symlink or anything but a file.
fn open_log(path: &Path) -> Result<File, (String, String)> {
    use rustix::fs::{FileType, Mode, OFlags};
    let shown = path.display();
    let flags = OFlags::WRONLY
        | OFlags::CREATE
        | OFlags::TRUNC
        | OFlags::CLOEXEC
        | OFlags::NOFOLLOW
        | OFlags::NONBLOCK;
    let fd = match rustix::fs::open(path, flags, Mode::RUSR | Mode::WUSR) {
        Ok(fd) => fd,
        Err(errno) => {
            let (what, remove) = match errno {
                rustix::io::Errno::LOOP => ("a symlink", "rm"),
                rustix::io::Errno::ISDIR => ("a folder", "rm -r"),
                rustix::io::Errno::NXIO => ("a special file", "rm"),
                _ => {
                    return Err((
                        format!("cannot open the log {shown}: {errno}"),
                        String::new(),
                    ));
                }
            };
            return Err((
                format!("{shown} is {what}, not the log of this session"),
                format!("remove it with `{remove} {shown}`"),
            ));
        }
    };
    let stat = rustix::fs::fstat(&fd).map_err(|errno| {
        (
            format!("cannot open the log {shown}: {errno}"),
            String::new(),
        )
    })?;
    if !FileType::from_raw_mode(stat.st_mode).is_file() {
        return Err((
            format!("{shown} is a special file, not the log of this session"),
            format!("remove it with `rm {shown}`"),
        ));
    }
    Ok(File::from(fd))
}

/// A panic leaves `<pid>.crashed`, the panic text and the log. A broken pipe is a client that
/// went away, and exits 0.
fn install_crash_hook(crash: PathBuf, log: PathBuf) {
    std::panic::set_hook(Box::new(move |info| {
        if super::broken_pipe(info) {
            std::process::exit(0);
        }
        let mut text = format!("panic: {info}\n");
        if let Ok(bytes) = std::fs::read(&log) {
            text.push_str(&String::from_utf8_lossy(&bytes));
        }
        let _ = std::fs::write(&crash, text);
        eprintln!("{info}");
        std::process::exit(101);
    }));
}

fn remove_state_if_empty(state: &Path) {
    let Ok(mut entries) = std::fs::read_dir(state) else {
        return;
    };
    if entries.next().is_none() {
        let _ = std::fs::remove_dir(state);
    }
}

/// Runs jobs, viewers' commands and `play`'s ticks in order until a `close` closes the scene,
/// or nobody needs it: no command came for `idle`, or for `left` once the last page closed. A
/// page that watches it play needs it. Before the first
/// scene opens, every command but `open` gets `no_session` and changes nothing, and the process
/// ends `UNOPENED` after it started. An `open` that fails while no scene is open ends it at
/// once, and the socket is removed before the client reads the refusal, so a retry starts
/// clean. A session at its stop stays, so reads still answer there.
///
/// An engine slower than real time has its next tick due as soon as one ends. So a tick that ends
/// queues `Caught`, and the next one waits for it: what queued while the tick ran goes first. So
/// does one that is broken off, and the rest of it waits.
///
/// Returns why it ended, for the viewers, and the `close` or the failed `open` that ended it,
/// still unanswered.
fn serve(
    held: &mut Held,
    queue: &Receiver<Event>,
    idle: Duration,
    left: Duration,
    timer: Sender<()>,
) -> (&'static str, Option<(Job, Reply)>) {
    let mut timer = Some(timer);
    let mut last = wall();
    let mut had_page = false;
    let mut caught = true;
    loop {
        let watched = !held.watchers.viewers.is_empty();
        had_page |= watched;
        if caught && held.next_tick().is_some_and(|at| at <= wall()) {
            held.tick();
            caught = held.events.send(Event::Caught).is_err();
            // Nobody sees a session play that no page shows, so its ticks are no use of it.
            if watched {
                last = wall();
            }
        }
        // A tab left open on a paused session is not a command. One that shows it play has no
        // deadline: one taken from the last tick would already have passed when a busy machine
        // delivers this thread late, and the session would end in the middle of `play`.
        let quiet = (!watched || !held.live.playing())
            .then(|| last + if had_page && !watched { left } else { idle });
        let event = match [quiet, held.next_tick()].into_iter().flatten().min() {
            Some(at) => queue.recv_timeout(at.saturating_duration_since(wall())),
            None => queue.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match event {
            Ok(Event::Job(job)) => {
                let reply = held.run(&job);
                if let Data::Closed { .. } = reply.data {
                    return ("It was closed with `orbe close`.", Some((*job, reply)));
                }
                // The socket goes before the client reads this refusal. A retry then finds
                // nothing, as it would have on the first try. A scene that was already open
                // stays: a refused open leaves that session as it was.
                if reply.error.is_some()
                    && !held.live.is_open()
                    && matches!(
                        &job.request,
                        Ok(Request {
                            ask: Ask::Run(Ok(Command::Open(_))),
                            ..
                        })
                    )
                {
                    return ("No scene was opened.", Some((*job, reply)));
                }
                job.answer(&reply);
                held.after(&reply);
                if let Data::Opened { .. } = reply.data {
                    timer = None;
                }
                // After it ran, since a `step` can take longer than the wait.
                last = wall();
            }
            Ok(Event::Viewer(viewer)) => {
                held.viewer(viewer);
                last = wall();
            }
            // A file that changed is no command, so the idle hour runs on.
            Ok(Event::Tested(look, message)) => {
                if held.tested.keeps(look, &message) {
                    held.watchers.send(|| Out::Text(Arc::clone(&message)));
                }
            }
            Ok(Event::Unopened) if timer.is_some() => return ("No scene was opened.", None),
            Ok(Event::Unopened) => {}
            // An engine that never catches up gets here only by `Caught`.
            Ok(Event::Caught) | Err(RecvTimeoutError::Timeout) => {
                caught = true;
                if quiet.is_some_and(|at| at <= wall()) {
                    return ("Nobody used it for an hour.", None);
                }
            }
            Err(RecvTimeoutError::Disconnected) => return ("It stopped unexpectedly.", None),
        }
    }
}

/// Sends `Unopened` once `wait` has passed and no accepted connection is still being read,
/// unless the first scene opens before then and drops the sender this returns.
fn unopened_timer(events: Sender<Event>, wait: Duration, reading: Arc<AtomicUsize>) -> Sender<()> {
    let (timer, opened) = mpsc::channel();
    thread::spawn(move || {
        let mut wait = wait;
        while opened.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
            if reading.load(Ordering::SeqCst) == 0 {
                let _ = events.send(Event::Unopened);
                return;
            }
            wait = RECHECK;
        }
    });
    timer
}

/// `ORBE_TEST_IDLE_TIMEOUT`, which also caps `UNOPENED`, `ORBE_TEST_LEFT_TIMEOUT`, and `ORBE_TEST_READ_DELAY`, how long
/// the process waits before it reads its first connection's request. `ORBE_TEST_LISTEN_WAIT` is
/// how long `open` waits for the process to listen, and `ORBE_TEST_START_DELAY` how long the
/// process waits before it does. A release build has none of these switches.
#[cfg(debug_assertions)]
pub(super) fn test_duration(name: &str) -> Option<Duration> {
    std::env::var(name)
        .ok()
        .and_then(|text| orbe_session::Duration::parse(&text).ok())
        .map(|duration| Duration::from_nanos(duration.as_ps() / 1000))
}

/// `ORBE_TEST_STOP` from the shell that ran `open`, a test seam for a stop shorter than 2 hours.
/// A release build ignores it.
fn test_stop(text: Option<&str>) -> Result<Option<(orbe_session::Duration, String)>, Error> {
    #[cfg(not(debug_assertions))]
    {
        let _ = text;
        return Ok(None);
    }
    #[cfg(debug_assertions)]
    {
        let Some(text) = text else {
            return Ok(None);
        };
        let stop = orbe_session::Duration::parse(text).map_err(|reason| {
            Error::new(
                Code::Usage,
                format!("ORBE_TEST_STOP={text} is not a duration: {reason}"),
                "set ORBE_TEST_STOP to a duration such as 50ms, or unset it",
            )
        })?;
        Ok(Some((stop, "ORBE_TEST_STOP".into())))
    }
}

/// The threads a picture draws on. The picture is the same on any number.
pub(crate) fn render_threads() -> usize {
    thread::available_parallelism().map_or(1, |n| n.get().min(8))
}

/// The command that opens `scene`, a real path, again on a page, run in its project's folder.
/// There a scene opens in the session orbe names for it, unless the person named one.
fn reopen(name: &Name, scene: &Path) -> String {
    let folder = scene.parent().map_or(scene, project_folder);
    let file = scene.strip_prefix(folder).unwrap_or(scene);
    let file = file.display().to_string();
    let plain = |c: char| c.is_alphanumeric() || "/._-".contains(c);
    let mut command = String::from("orbe open");
    if file != "scene.jsonc" {
        command.push_str(&if file.chars().all(plain) && !file.starts_with('-') {
            format!(" {file}")
        } else {
            format!(" './{}'", file.replace('\'', r"'\''"))
        });
    }
    if name.is_of(folder).is_some() {
        command.push_str(&format!(" --session {name}"));
    }
    command + " --headed"
}

/// `to` from the folder `from`, both real paths, such as `../scene.jsonc`.
pub(super) fn relative(from: &Path, to: &Path) -> PathBuf {
    let from: Vec<Component> = from.components().collect();
    let to: Vec<Component> = to.components().collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = std::iter::repeat_n(Component::ParentDir, from.len() - common);
    up.chain(to[common..].iter().copied()).collect()
}

/// Binds the socket. The caller holds the session lock, so a socket file left by a process
/// that ended is this start's to replace. A socket that still answers is another start's.
fn bind(socket: &Path) -> io::Result<UnixListener> {
    match UnixListener::bind(socket) {
        Ok(listener) => Ok(listener),
        Err(error) if error.kind() == io::ErrorKind::AddrInUse => replace_dead(socket, error),
        Err(error) => Err(error),
    }
}

/// Replaces a socket nothing answers on. A file that is already gone is bound. A socket that
/// answers, or anything that is not a socket, stays.
fn replace_dead(socket: &Path, busy: io::Error) -> io::Result<UnixListener> {
    match std::fs::symlink_metadata(socket) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => UnixListener::bind(socket),
        Err(error) => Err(error),
        Ok(meta) if !meta.file_type().is_socket() || UnixStream::connect(socket).is_ok() => {
            Err(busy)
        }
        Ok(_) => {
            if let Err(error) = std::fs::remove_file(socket)
                && error.kind() != io::ErrorKind::NotFound
            {
                return Err(error);
            }
            UnixListener::bind(socket)
        }
    }
}

/// A file's identity, so the process removes only the socket it bound and the log it got.
fn inode(path: &Path) -> Option<(u64, u64)> {
    std::fs::symlink_metadata(path)
        .ok()
        .map(|m| (m.dev(), m.ino()))
}

/// Counts each accepted connection in `reading` until its request is queued or it ends.
/// `EMFILE` and `ENFILE` wait and try again. Closing the listener ends the loop.
fn accept(
    listener: UnixListener,
    jobs: &Sender<Event>,
    reading: &Arc<AtomicUsize>,
    closing: &Arc<AtomicBool>,
) {
    #[cfg(debug_assertions)]
    let mut delay = test_duration("ORBE_TEST_READ_DELAY");
    #[cfg(not(debug_assertions))]
    let mut delay: Option<Duration> = None;
    let mut backoff = Duration::from_millis(20);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                backoff = Duration::from_millis(20);
                reading.fetch_add(1, Ordering::SeqCst);
                let (jobs, reading, delay) = (jobs.clone(), Arc::clone(reading), delay.take());
                let closing = Arc::clone(closing);
                thread::spawn(move || {
                    if let Some(delay) = delay {
                        thread::sleep(delay);
                    }
                    connection(stream, &jobs, &closing);
                    reading.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if too_many_files(&error) => {
                thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_millis(200));
            }
            Err(_) => break,
        }
    }
}

fn too_many_files(error: &io::Error) -> bool {
    let Some(code) = error.raw_os_error() else {
        return false;
    };
    matches!(
        rustix::io::Errno::from_raw_os_error(code),
        rustix::io::Errno::MFILE | rustix::io::Errno::NFILE
    )
}

fn connection(stream: UnixStream, jobs: &Sender<Event>, closing: &AtomicBool) {
    let Some(line) = read_line(&mut BufReader::new(&stream)) else {
        return;
    };
    let request = serde_json::from_str::<Request>(&line).map_err(|error| {
        Error::new(
            Code::Usage,
            format!("the session process could not read the request: {error}"),
            "run the `orbe` that started the session",
        )
    });
    if matches!(
        &request,
        Ok(Request {
            ask: Ask::Run(Ok(Command::Close)),
            ..
        })
    ) {
        closing.store(true, Ordering::Relaxed);
    }
    let hung_up = Arc::new(AtomicBool::new(false));
    if let Ok(watched) = stream.try_clone() {
        let hung_up = Arc::clone(&hung_up);
        thread::spawn(move || {
            let mut rest = [0; 64];
            while matches!((&watched).read(&mut rest), Ok(n) if n > 0) {}
            hung_up.store(true, Ordering::Relaxed);
        });
    }
    let _ = jobs.send(Event::Job(Box::new(Job {
        request,
        hung_up,
        client: stream,
    })));
}

/// The wall clock, which paces `play`, spaces frames and times the waits. It decides when time
/// moves, never what a reply at a given time says.
#[expect(clippy::disallowed_methods, reason = "`play` runs on the wall clock")]
pub(super) fn wall() -> Instant {
    Instant::now()
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbe_session::Step;

    #[test]
    fn a_page_says_the_command_that_opens_its_scene_again() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("scene.jsonc"), "{}").unwrap();
        for (name, file, command) in [
            ("fan-12345678", "scene.jsonc", "orbe open --headed"),
            (
                "hand@1a2b3c4d",
                "b.jsonc",
                "orbe open b.jsonc --session hand --headed",
            ),
            (
                "fan-b-1a2b3c4d",
                "my b.jsonc",
                "orbe open './my b.jsonc' --headed",
            ),
        ] {
            let name = Name::of_state(name).unwrap();
            assert_eq!(reopen(&name, &project.path().join(file)), command);
        }
    }

    #[test]
    fn client_deadline_exceeds_step_budget() {
        let step = Ask::Run(Ok(Command::Step(Step::For(
            orbe_session::Duration::from_ms(1),
        ))));
        assert!(super::super::reply_deadline(&step) > STEP_BUDGET);
    }

    /// `open` hands the page's models over without the viewer's `scene` message, which places
    /// every part and reads its model, and builds it once a viewer joins, for the next one too.
    #[test]
    #[cfg(debug_assertions)]
    fn an_open_builds_the_viewers_scene_once_a_viewer_joins() {
        let block = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks/nano-button-led");
        let state = tempfile::tempdir().unwrap();
        let (events, _queue) = mpsc::channel();
        let mut held = Held {
            name: Name::parse("t").unwrap(),
            live: Live::new("t", Files::disk()),
            scene: None,
            watchers: Watchers::default(),
            hands: Hands::default(),
            gestures: Gestures::default(),
            url: None,
            models: Arc::new(Mutex::new(BTreeMap::new())),
            tested: Tested::default(),
            events,
            ticked: None,
            played: None,
            closing: Arc::new(AtomicBool::new(false)),
            watch: Watch::start(|_| Look::Going, |_| {}, |_, _| {}),
            seams: Seams::from_env(),
            scene_file: state.path().join("scene"),
            film: None,
        };
        for command in [
            Command::Open(block.join("scene.jsonc")),
            Command::Step(Step::For(orbe_session::Duration::from_ms(5))),
        ] {
            let job = Job {
                request: Ok(Request {
                    cwd: block.display().to_string(),
                    ask: Ask::Run(Ok(command)),
                    stop: None,
                    step_budget: None,
                    chip_time: false,
                }),
                hung_up: Arc::new(AtomicBool::new(false)),
                client: UnixStream::pair().unwrap().0,
            };
            let reply = held.run(&job);
            assert!(reply.ok(), "{}", reply.text());
            held.after(&reply);
        }
        assert!(!held.models.lock().unwrap().is_empty());
        assert_eq!(orbe_session::scenes_built(), 0);
        let (out, shown) = mpsc::channel();
        held.viewer(Viewer::Joined(1, out.clone()));
        assert!(matches!(shown.try_recv(), Ok(Out::Text(scene)) if scene.contains("\"scene\"")));
        held.viewer(Viewer::Joined(2, out));
        assert_eq!(orbe_session::scenes_built(), 1);
    }
}
