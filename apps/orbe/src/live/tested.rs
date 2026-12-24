//! Tells the session when the page's test result changes. A thread looks at the files the result
//! rests on while a page is open, and reads them again only when one changed. The result itself
//! comes from [`crate::tested`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use super::daemon::{Event, wall};
use crate::tested;

/// How often the thread looks for a changed file.
const EVERY: Duration = Duration::from_millis(500);

/// A look at a folder of thousands of sources takes long, so the wait after it is this many times
/// as long, and an idle session leaves the processor alone.
const REST: u32 = 50;

/// The open scene the thread looks at.
struct Target {
    /// Which `open` it is from, so an answer about an earlier one is dropped.
    opened: u64,
    scene: PathBuf,
    /// What its files held then, as [`orbe_session::Live::read_hash`] gives it.
    read: String,
}

/// An answer: the `tested` message for one `open`.
pub(super) struct Answer {
    opened: u64,
    message: Arc<str>,
}

/// The session's side: what it asked the thread, and the last answer.
#[derive(Default)]
pub(super) struct Tested {
    ask: Option<Sender<Option<Target>>>,
    opened: u64,
    message: Option<Arc<str>>,
}

impl Tested {
    /// Looks at `scene`, its real path with what its files held when it opened, or at nothing.
    /// The last answer is dropped, since it was about something else.
    pub(super) fn look_at(&mut self, scene: Option<(PathBuf, String)>, events: &Sender<Event>) {
        self.opened += 1;
        self.message = None;
        if scene.is_none() && self.ask.is_none() {
            return;
        }
        let opened = self.opened;
        let target = scene.map(|(scene, read)| Target {
            opened,
            scene,
            read,
        });
        let ask = self.ask.get_or_insert_with(|| {
            let (ask, asked) = mpsc::channel();
            let events = events.clone();
            thread::spawn(move || watch(&asked, &events));
            ask
        });
        let _ = ask.send(target);
    }

    /// Keeps `answer` and gives its message, unless it is about an earlier `open`.
    pub(super) fn answered(&mut self, answer: Answer) -> Option<Arc<str>> {
        if answer.opened != self.opened {
            return None;
        }
        self.message = Some(Arc::clone(&answer.message));
        Some(answer.message)
    }

    /// The last answer, for a viewer that joins.
    pub(super) fn message(&self) -> Option<Arc<str>> {
        self.message.clone()
    }
}

/// Answers for the last target asked, at once and after each change, until the session ends.
fn watch(asked: &Receiver<Option<Target>>, events: &Sender<Event>) {
    let mut target: Option<Target> = None;
    let mut watched: Option<tested::Watched> = None;
    let mut last: Option<tested::Signature> = None;
    let mut sent = String::new();
    let mut every = EVERY;
    loop {
        let next = if target.is_some() {
            match asked.recv_timeout(every) {
                Ok(next) => Some(next),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match asked.recv() {
                Ok(next) => Some(next),
                Err(_) => return,
            }
        };
        if let Some(next) = next {
            target = asked.try_iter().last().unwrap_or(next);
            (watched, last) = (None, None);
            sent.clear();
        }
        let Some(Target {
            opened,
            scene,
            read,
        }) = &target
        else {
            continue;
        };
        let began = wall();
        let before = watched.as_ref().map(tested::Watched::signature);
        every = EVERY.max(began.elapsed() * REST);
        if last.is_some() && before == last {
            continue;
        }
        let look = orbe_scene::as_command(|| tested::look(scene, read));
        // A file may change between its read and this, so the look stands only when nothing
        // moved around it. Until then the next round looks again.
        let after = look.watched.signature();
        last = (look.sure && before.as_ref() == Some(&after)).then_some(after);
        watched = Some(look.watched);
        let message = serde_json::to_string(&look.message).expect("a message serializes");
        if message == sent {
            continue;
        }
        sent.clone_from(&message);
        let answer = Answer {
            opened: *opened,
            message: message.into(),
        };
        if events.send(Event::Tested(answer)).is_err() {
            return;
        }
    }
}
