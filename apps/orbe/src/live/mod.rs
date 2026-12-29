//! The live commands from a shell. Each `orbe <command>` sends one request to its session's
//! process and prints the reply as `orbe test -v` prints that line.
//!
//! The wire is JSON lines on a Unix socket: the client writes one `Request` line, the process
//! writes one `Reply` line and closes. A client that hangs up first, as Ctrl-C does, cancels a
//! running `step`, whose reply still comes back.
//!
//! `orbe open`, and `orbe get` with nothing after it, also ask the process for the page's URL.
//! `open --headed` opens it in the default browser.

mod card;
mod chip_time;
mod daemon;
mod film;
mod gestures;
mod page;
mod place;
mod tested;
mod viewer;

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use orbe_scene::Text;
use orbe_session::{
    Code, Command, Data, Error, Reading, Ref, Reply, Show, Spec, State, speed_note,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) use place::pid_alive;
use place::{Name, Place};

use crate::render::Render;

/// One request: what it asks, and the client's working folder. `open` reads its scene from
/// that folder and `get` shows the scene's path from it, so paths read as they would in
/// `orbe test`. `stop` is `ORBE_TEST_STOP` from the shell that ran `open`, and `step_budget`
/// is `ORBE_TEST_STEP_BUDGET` from the shell that ran `step` (both debug-only test seams).
#[derive(Debug, Serialize, Deserialize)]
struct Request {
    cwd: String,
    ask: Ask,
    stop: Option<String>,
    #[serde(default)]
    step_budget: Option<String>,
    /// `step --chip-time`: the reply says where each chip's time went.
    #[serde(default)]
    chip_time: bool,
}

#[derive(Debug, Serialize, Deserialize)]
enum Ask {
    /// A live command, or the usage error its words gave. A usage error goes to the process
    /// only so the refusal can carry the session's real time and state.
    Run(Result<Command, Error>),
    /// The viewer's URL. `page` is the folder `ORBE_VIEWER_DIR` names, from the client's.
    Show { page: Option<PathBuf> },
    /// A picture of the layout as it stands, written to a file.
    Render(Render),
    /// `get --out`. The process writes an SD card's files to `out` itself, since a reply cannot
    /// hold them. It films `screen`, or the scene's only one, while `step --out` runs. Anything
    /// else comes back in the reply, for the client to write.
    Out {
        command: Command,
        out: PathBuf,
        screen: Option<Box<Ref>>,
    },
}

/// The longest line either side reads.
const LINE: u64 = 2 << 20;

/// `open` waits this long for a process it started to listen, polling every `POLL`. A start
/// takes some 20 ms, and seconds when a busy disk has to hand over the program first. A process
/// that ends is seen at the next poll. One that never listens would otherwise hang the command.
const LISTEN: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(10);

/// How many times `open` reaches a process, when the one it reached ended before it answered.
const TRIES: u32 = 5;

/// A process that answered on its way out is given this many 2 ms looks, 3 s, to end: longer
/// than it waits for its viewers to take their close.
const ENDING: u32 = 1500;

/// A dead session's log is kept only once its process has exited, which it is given this many
/// 2 ms looks, 2 s, to do. A busy machine can be that slow to end a process.
const CRASH_LOOKS: u32 = 1000;

/// A killed process can close a connection just before its socket, so a connection that ended
/// with no reply looks at a socket that still answers this many more times, `POLL` apart.
const DYING: u32 = 10;

fn read_line(reader: &mut impl BufRead) -> Option<String> {
    let mut line = String::new();
    match reader.take(LINE).read_line(&mut line) {
        Ok(n) if n > 0 && line.ends_with('\n') => Some(line),
        _ => None,
    }
}

/// A print to a pipe the reader closed. The process exits 0 instead of panicking with 101.
pub(crate) fn broken_pipe(info: &std::panic::PanicHookInfo<'_>) -> bool {
    if info
        .payload()
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == ErrorKind::BrokenPipe)
    {
        return true;
    }
    let text = info
        .payload()
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| info.payload().downcast_ref::<&str>().copied())
        .unwrap_or("");
    text.contains("Broken pipe") || text.contains("os error 32")
}

/// `orbe daemon --session <name>`.
pub fn daemon(session: &str) -> ExitCode {
    match Name::of_state(session) {
        Ok(name) => daemon::run(&name),
        Err(message) => {
            eprintln!("error[usage]: {message}");
            ExitCode::from(2)
        }
    }
}

/// The words of one live command, without the flags every live command shares.
struct Invocation {
    words: Vec<String>,
    session: Option<String>,
    all: bool,
    /// `open --headed`: open the page in a browser, and fail when there is none to open.
    headed: bool,
    browser: bool,
    /// `step --edges` and `get --art`: what the reply prints beyond its default.
    show: Show,
    /// `get --out <file>`: where the screen, the serial text or an SD card's files go, or
    /// `step --out <file>`: where the film of the screen goes.
    out: Option<String>,
    /// `step --out <file> --screen <ref>`: the screen to film.
    screen: Option<Box<Ref>>,
    /// `step --chip-time`.
    chip_time: bool,
}

impl Invocation {
    fn parse(spec: &Spec, args: &[String]) -> Result<Invocation, String> {
        let mut invocation = Invocation {
            words: Vec::new(),
            session: None,
            all: false,
            headed: false,
            browser: true,
            show: Show::default(),
            out: None,
            screen: None,
            chip_time: false,
        };
        let (words, flags) = crate::split_live(spec.name, args);
        invocation.words = words;
        for (flag, value) in flags {
            match flag {
                "--session" => {
                    let name = value.ok_or("`--session` takes a name")?;
                    one_session(&mut invocation.session, name)?;
                }
                "--all" => invocation.all = true,
                "--headed" => invocation.headed = true,
                "--no-browser" => invocation.browser = false,
                "--edges" => invocation.show.edges = Some(Vec::new()),
                "--art" => invocation.show.art = true,
                "--chip-time" => invocation.chip_time = true,
                "--out" => {
                    let file = value.ok_or("`--out` takes a file, such as `--out lcd.png`")?;
                    invocation.out = Some(file.to_string());
                }
                "--screen" => {
                    let screen = value.ok_or("`--screen` takes a screen, such as `@oled`")?;
                    invocation.screen = Some(Ref::parse(screen)?.into());
                }
                _ => {
                    if let Some(name) = flag.strip_prefix("--session=") {
                        one_session(&mut invocation.session, name)?;
                    } else if let Some(pins) = flag.strip_prefix("--edges=") {
                        invocation.show.edges = Some(
                            pins.split(',')
                                .filter(|pin| !pin.is_empty())
                                .map(|pin| pin.trim_start_matches('@').to_string())
                                .collect(),
                        );
                    } else if let Some(file) = flag.strip_prefix("--out=") {
                        invocation.out = Some(file.to_string());
                    } else if let Some(screen) = flag.strip_prefix("--screen=") {
                        invocation.screen = Some(Ref::parse(screen)?.into());
                    }
                }
            }
        }
        if invocation.all && !invocation.words.is_empty() {
            return Err("`close --all` takes no other arguments".into());
        }
        if invocation.screen.is_some() && invocation.out.is_none() {
            return Err("`--screen` goes with `--out <file>.gif`".into());
        }
        if !invocation.browser && !invocation.headed {
            return Err("`--no-browser` goes with `--headed`".into());
        }
        Ok(invocation)
    }
}

/// `--session` once. The same name again counts once. Two names are a usage error, as on
/// `orbe render`, which takes the flag once.
fn one_session(have: &mut Option<String>, name: &str) -> Result<(), String> {
    if have.as_ref().is_some_and(|old| old != name) {
        return Err("the argument '--session <NAME>' cannot be used multiple times".into());
    }
    *have = Some(name.to_string());
    Ok(())
}

/// `orbe <command> [--session <name>] [--json]`.
pub fn main(spec: &Spec, args: &[String]) -> ExitCode {
    let json = crate::flag_words(spec.name, args).any(|arg| arg == "--json");
    let flags = match spec.name {
        "open" => " [--headed [--no-browser]]",
        _ => "",
    };
    let answer = Invocation::parse(spec, args)
        .map_err(|message| {
            refusal(
                "",
                Code::Usage,
                message,
                format!("usage: orbe {}{flags}", spec.usage),
            )
        })
        .and_then(|invocation| {
            // `open` names its scene, or none for the project's own `scene.jsonc`.
            let opening = (spec.name == "open").then(|| {
                invocation
                    .words
                    .first()
                    .map(String::as_str)
                    .unwrap_or_default()
            });
            let mut client = Client::new(invocation.session.as_deref(), opening)?;
            client.chip_time = invocation.chip_time;
            if invocation.all {
                return client.close_all().map(Answer::All);
            }
            let done = client.run(spec, &invocation).map_err(|mut refused| {
                if spec.name == "open"
                    && let Some(note) = client.still_open()
                {
                    refused.error.hint = with_note(&refused.error.hint, &note);
                }
                refused
            })?;
            let ok = matches!(&done, Done::Reply(reply) if reply.ok()) || done.exit() == 0;
            let note = if spec.name == "open" && !ok {
                client.still_open()
            } else {
                client.after(spec.name, ok)
            };
            if let (Some(file), Done::Reply(reply)) = (&invocation.out, &done)
                && reply.ok()
                && !matches!(reply.data, Data::Taken { .. } | Data::Stepped(_))
            {
                let wrote = write_out(reply, Path::new(file))
                    .map_err(|message| client.refuse(Code::IoError, message, ""))?;
                return Ok(Answer::Wrote(done, wrote, invocation.show));
            }
            // `open`, and `get` with nothing after it, name the page. Only `--headed` asked for
            // it, so without the flag an orbe that serves no page just prints no address.
            let names_page =
                spec.name == "open" || (spec.name == "get" && invocation.words.is_empty());
            match done {
                Done::Reply(reply) if names_page && reply.ok() => {
                    let page = client.page();
                    if invocation.headed || page.as_ref().is_ok_and(|page| page.ok()) {
                        let browser = invocation.headed && invocation.browser;
                        return Ok(Answer::Page(reply, page, browser, note));
                    }
                    Ok(Answer::One(Done::Reply(reply), invocation.show, note))
                }
                done => Ok(Answer::One(done, invocation.show, note)),
            }
        });
    match answer {
        Ok(Answer::One(done, show, note)) => {
            let (film, chip_time) = match &done {
                Done::Reply(reply) => (reply.film.as_ref(), reply.chip_time.as_ref()),
                _ => (None, None),
            };
            if json {
                let mut envelope = done.json_with(&show);
                if let Some(film) = film {
                    envelope["data"]["wrote"] = json!(film);
                }
                if let Some(chip_time) = chip_time {
                    envelope["data"]["chip_time"] = json!(chip_time);
                }
                if let (Some(note), Some(error)) = (&note, envelope.get_mut("error")) {
                    let hint = error["hint"].as_str().unwrap_or_default();
                    error["hint"] = with_note(hint, note).into();
                }
                print_json(&envelope);
            } else {
                crate::out::line(&done.text_with(&show));
                if let Some(chip_time) = chip_time {
                    // A long reply goes to a file, and the list asked for prints whole after it.
                    crate::out::flush();
                    println!("{}", chip_time::text(chip_time));
                }
                if let Some(film) = film {
                    println!("wrote {film}");
                }
                if let Some(note) = note {
                    println!("{note}");
                }
                // Wall time is not a result, so it goes to stderr.
                if let Done::Reply(reply) = &done
                    && let Some(speed) = speed_note(reply)
                {
                    eprintln!("{speed}");
                }
            }
            ExitCode::from(done.exit())
        }
        Ok(Answer::Wrote(done, wrote, show)) => {
            if json {
                let mut envelope = done.json_with(&show);
                envelope["data"]["wrote"] = json!(wrote);
                print_json(&envelope);
            } else {
                let text = done.text_with(&show);
                let first = text.as_str().lines().next().unwrap_or("");
                println!("{first}\nwrote {wrote}");
            }
            ExitCode::from(done.exit())
        }
        Ok(Answer::Page(reply, page, browser, note)) => {
            let exit = print_page(&reply, &page, note.as_deref(), json);
            if browser
                && let Ok(page) = &page
                && let Data::Viewer { viewers: 0, .. } = &page.data
            {
                open_browser(page);
            }
            exit
        }
        Ok(Answer::All(closed)) => print_all(&closed, json),
        Err(refused) => {
            if json {
                print_json(&refused.json());
            } else {
                eprintln!("{}", refused.text());
            }
            ExitCode::from(refused.exit())
        }
    }
}

/// An error's hint, then `note`.
fn with_note(hint: &str, note: &str) -> String {
    match hint {
        "" => note.to_string(),
        hint => format!("{hint}; {note}"),
    }
}

/// An RGB565 colour as red, green and blue, as the pictures and films orbe writes show it.
fn rgb(colour: u16) -> [u8; 3] {
    let (r, g, b) = (colour >> 11, (colour >> 5) & 0x3f, colour & 0x1f);
    [
        (r * 255 / 31) as u8,
        (g * 255 / 63) as u8,
        (b * 255 / 31) as u8,
    ]
}

/// Writes `get --out`'s file: a screen as `.png`, `.rgb565` or `.screen` rows, or the serial text
/// to any file. The text says what it wrote, such as `lcd.png, 240x240`.
fn write_out(reply: &Reply, file: &Path) -> Result<String, String> {
    let shown = file.display();
    let extension = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    let (bytes, what) = match &reply.data {
        Data::Serial(ports) => {
            let text = orbe_session::serial_file(ports);
            let size = format!("{} bytes", text.len());
            (text.into_bytes(), size)
        }
        Data::Got(got) => {
            let Reading::Screen(screen) = &got.value else {
                return Err(format!("{NO_OUT}, and {} is none of them", got.target));
            };
            let Some(glass) = &screen.pixels else {
                return Err(format!("{} sent no pixels", got.target));
            };
            let pixels: Vec<Option<u16>> = glass
                .hex
                .as_bytes()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|digits| {
                    std::str::from_utf8(digits)
                        .ok()
                        .and_then(|d| u16::from_str_radix(d, 16).ok())
                })
                .collect();
            let size = format!("{}x{}", glass.width, glass.height);
            let bytes = match extension {
                "png" => {
                    let mut bytes = Vec::with_capacity(pixels.len() * 3);
                    for pixel in &pixels {
                        bytes.extend_from_slice(&rgb(pixel.unwrap_or(0)));
                    }
                    crate::png::rgb(u32::from(glass.width), u32::from(glass.height), &bytes, "")
                }
                "rgb565" => pixels
                    .iter()
                    .flatten()
                    .flat_map(|p| p.to_be_bytes())
                    .collect(),
                "screen" => {
                    let mut rows = screen.rows.join("\n");
                    rows.push('\n');
                    rows.into_bytes()
                }
                _ => {
                    return Err(format!(
                        "`{shown}` is not a picture file orbe writes; name it `.png`, `.screen` or `.rgb565`"
                    ));
                }
            };
            (bytes, size)
        }
        _ => return Err(NO_OUT.into()),
    };
    fs::write(file, bytes).map_err(|error| format!("cannot write `{shown}`: {error}"))?;
    if matches!(reply.data, Data::Got(_)) {
        crate::log::picture(file);
    }
    Ok(format!("{shown}, {what}"))
}

/// What `--out` writes.
const NO_OUT: &str = "`--out` writes a screen, the serial text or the files of an SD card";

enum Answer {
    /// The reply, and for `open` of a scene's own session beside another of the project's,
    /// the line that names it, or for an `open` that was refused, the line that names the scene
    /// still open.
    One(Done, Show, Option<String>),
    /// `get --out`: the reply, and the file it wrote.
    Wrote(Done, String, Show),
    /// `open`, and `get` with nothing after it: the reply, the page's address, whether to open
    /// it in a browser, and `One`'s line.
    Page(
        Box<Reply>,
        Result<Box<Reply>, Refusal>,
        bool,
        Option<String>,
    ),
    All(Closed),
}

/// What `close --all` closed, and the sessions of other projects it left open.
struct Closed {
    closed: Vec<Result<Done, Refusal>>,
    /// Each with the project folder its name counts in, when a person gave it.
    others: Vec<(Name, Option<String>)>,
}

/// `orbe render [--view ...] [--focus @ref] [--labels ...] [--pieces ...] [--out <file>]`.
pub fn render(session: Option<&str>, mut ask: Render, json: bool) -> ExitCode {
    let mut out = PathBuf::new();
    let rendered = Client::new(session, None).and_then(|client| {
        ask.out = Path::new(&client.cwd).join(&ask.out);
        out.clone_from(&ask.out);
        match client.find()? {
            Found::Listening(stream) => client.send(stream, Ask::Render(ask)),
            Found::Missing => Err(client.no_session()),
            Found::Stale => Err(client.stale_session()),
        }
    });
    match rendered {
        Ok(reply) => {
            if reply.ok() {
                crate::log::picture(&out);
            }
            if json {
                print_json(&reply.json());
            } else if reply.ok() {
                crate::out::line(&reply.text_with(&Show::default()));
            } else {
                eprintln!("{}", reply.text());
            }
            ExitCode::from(reply.exit())
        }
        Err(refused) => {
            if json {
                print_json(&refused.json());
            } else {
                eprintln!("{}", refused.text());
            }
            ExitCode::from(refused.exit())
        }
    }
}

/// The reply of `open` or of `get` with nothing after it, then the page's address, or the error
/// that kept `open --headed` from it, with that error's exit code. With `--json`, one envelope:
/// the reply's, with the address in `data.url` and how many viewers were connected in
/// `data.viewers`, or `ok: false` and the error.
fn print_page(
    reply: &Reply,
    page: &Result<Box<Reply>, Refusal>,
    note: Option<&str>,
    json: bool,
) -> ExitCode {
    let mut envelope = reply.json();
    let (error, exit) = match page {
        Ok(page) => (page.json()["error"].clone(), page.exit()),
        Err(refused) => (refused.json()["error"].clone(), refused.exit()),
    };
    if let Ok(Reply {
        data: Data::Viewer { url, viewers },
        ..
    }) = page.as_deref()
    {
        envelope["data"]["url"] = json!(url);
        envelope["data"]["viewers"] = json!(viewers);
    }
    if !error.is_null() {
        envelope["ok"] = false.into();
        envelope["error"] = error;
    }
    if json {
        print_json(&envelope);
    } else {
        crate::out::line(&reply.text_with(&Show::default()));
        if let Some(note) = note {
            println!("{note}");
        }
        match page {
            Ok(page) => crate::out::line(&page.text_with(&Show::default())),
            Err(refused) => eprintln!("{}", refused.text()),
        }
    }
    ExitCode::from(exit)
}

/// How long `orbe` waits for the browser launcher to hand the URL on before it returns: this
/// many polls, [`BROWSER_POLL`] apart, about 3 s.
const BROWSER_POLLS: u32 = 60;
const BROWSER_POLL: Duration = Duration::from_millis(50);

/// Opens the page's URL in the default browser. A browser that does not start leaves the URL to
/// open by hand. The launcher runs in its own process group, and `orbe` waits a moment for it
/// to hand the URL on, so a shell or agent that ends the command's group as soon as `orbe`
/// returns does not end the launcher before the browser has the URL.
fn open_browser(reply: &Reply) {
    let Data::Viewer { url, .. } = &reply.data else {
        return;
    };
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut command = std::process::Command::new(program);
    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.process_group(0);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            eprintln!("could not run `{program}` to open a browser: {error}; open the URL above");
            return;
        }
    };
    for _ in 0..BROWSER_POLLS {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return,
            Ok(Some(status)) => {
                eprintln!("`{program}` could not open a browser ({status}); open the URL above");
                return;
            }
            Ok(None) => std::thread::sleep(BROWSER_POLL),
            Err(_) => return,
        }
    }
}

/// Printed on stdout.
enum Done {
    /// The process's reply, success or failure, as `orbe test -v` prints it.
    Reply(Box<Reply>),
    /// `close` found a socket a crashed process left, and removed it.
    Stale(Stale),
    /// `close --all` found a process with no scene, which ends on its own.
    Unopened(Name),
}

struct Stale {
    session: Name,
    /// `<pid>.crashed` when the process left output.
    log: Option<PathBuf>,
}

impl Done {
    fn session(&self) -> &str {
        match self {
            Done::Reply(reply) => &reply.session,
            Done::Stale(stale) => stale.session.as_str(),
            Done::Unopened(session) => session.as_str(),
        }
    }

    fn text(&self) -> Text {
        self.text_with(&Show::default())
    }

    fn text_with(&self, show: &Show) -> Text {
        match self {
            Done::Reply(reply) => reply.text_with(show),
            Done::Stale(Stale { log, .. }) => {
                let mut text =
                    String::from("removed the socket of a process that ended without closing");
                if let Some(log) = log {
                    text.push_str(&format!("; its last output is in {}", log.display()));
                }
                text.into()
            }
            Done::Unopened(_) => {
                let text = "no scene is open; its process is starting or ending";
                text.to_string().into()
            }
        }
    }

    fn json(&self) -> Value {
        self.json_with(&Show::default())
    }

    fn json_with(&self, show: &Show) -> Value {
        match self {
            Done::Reply(reply) => reply.json_with(show),
            Done::Stale(Stale { session, log }) => {
                let mut entry =
                    json!({ "ok": true, "session": session.as_str(), "removed": "stale_socket" });
                if let Some(log) = log {
                    entry["log"] = log.display().to_string().into();
                }
                entry
            }
            Done::Unopened(session) => {
                json!({ "ok": true, "session": session.as_str(), "skipped": "no_scene" })
            }
        }
    }

    fn exit(&self) -> u8 {
        match self {
            Done::Reply(reply) => reply.exit(),
            Done::Stale(_) | Done::Unopened(_) => 0,
        }
    }
}

/// A refusal the client prints itself, on stderr or as one `--json` envelope. `at` is the
/// session's time and state when its process, or a missing socket, told the client. Without
/// it the envelope leaves them out rather than guess.
struct Refusal {
    session: Box<str>,
    error: Error,
    at: Option<(u64, State)>,
    /// The crash this command found, in the same place a process's reply puts it.
    previous_crash: Option<Box<str>>,
}

impl Refusal {
    fn reply(&self) -> Reply {
        let (t_ps, state) = self.at.unwrap_or((0, State::Closed));
        Reply {
            session: self.session.to_string(),
            t_ps,
            state,
            data: Data::None,
            error: Some(self.error.clone()),
            previous_crash: self.previous_crash.as_deref().map(str::to_string),
            pace: None,
            film: None,
            chip_time: None,
        }
    }

    fn text(&self) -> String {
        self.reply().text()
    }

    fn json(&self) -> Value {
        let mut envelope = self.reply().json();
        if self.at.is_none()
            && let Some(fields) = envelope.as_object_mut()
        {
            fields.remove("t_ms");
            fields.remove("state");
        }
        envelope
    }

    fn exit(&self) -> u8 {
        self.reply().exit()
    }
}

fn refusal(
    session: &str,
    code: Code,
    message: impl Into<String>,
    hint: impl Into<String>,
) -> Refusal {
    Refusal {
        session: session.into(),
        error: Error::new(code, message, hint),
        at: None,
        previous_crash: None,
    }
}

enum Found {
    Missing,
    Listening(UnixStream),
    /// A socket nothing answers on, which a crashed process left.
    Stale,
}

/// The session of the scene `open` last opened in this project, the name `last` in the
/// project's session folder holds, while its process runs.
fn last_opened(place: &Place, project: &Name) -> Option<Name> {
    let text = fs::read_to_string(place.state(project).join("last")).ok()?;
    let name = Name::parse(text.trim()).ok()?;
    place.runs(&name).then_some(name)
}

/// One session, as this shell names it.
struct Client {
    name: Name,
    /// Named with `--session`, or a session of a scene's own, so a hint repeats it.
    /// `ORBE_SESSION` stays set by itself.
    flagged: bool,
    /// The project's own session, the one its `scene.jsonc` opens in, when nothing named
    /// this one. `None` under `--session` or `ORBE_SESSION`.
    project: Option<Name>,
    place: Place,
    socket: PathBuf,
    cwd: String,
    /// Whether what it sends is a `step --chip-time`.
    chip_time: bool,
}

impl Client {
    /// The session `--session` or `ORBE_SESSION` names. Else, for `open`, `opening` is the
    /// scene it names, empty for none: the project's `scene.jsonc` opens in the project's
    /// session, and any other scene in one of its own, so two scenes in one project keep
    /// separate sessions. Any other command reaches the session of the scene `open` last
    /// opened here while it runs, else the project's.
    fn new(flag: Option<&str>, opening: Option<&str>) -> Result<Client, Refusal> {
        let shown = flag.unwrap_or_default();
        let cwd = std::env::current_dir()
            .and_then(|dir| dir.canonicalize())
            .map_err(|error| {
                refusal(
                    shown,
                    Code::IoError,
                    format!("cannot read the working folder: {error}"),
                    "run `orbe` from a folder that exists",
                )
            })?
            .into_os_string()
            .into_string()
            .map_err(|cwd| {
                refusal(
                    shown,
                    Code::IoError,
                    format!(
                        "the working folder {} is not UTF-8, and the session process needs a UTF-8 path",
                        Path::new(&cwd).display()
                    ),
                    "run `orbe` from a folder whose path is UTF-8",
                )
            })?;
        let env = std::env::var("ORBE_SESSION").ok().filter(|n| !n.is_empty());
        if let Some(text) = flag.or(env.as_deref()) {
            let name = Name::parse(text).map_err(|message| {
                refusal(
                    text,
                    Code::Usage,
                    message,
                    "name it with `--session <name>` or ORBE_SESSION",
                )
            })?;
            let place = Place::find()
                .map_err(|(message, hint)| refusal(name.as_str(), Code::IoError, message, hint))?;
            let name = place.given(name, Path::new(&cwd), opening.filter(|s| !s.is_empty()));
            return Client::named(name, flag.is_some(), place, cwd);
        }
        let project = Name::default_for(Path::new(&cwd), None);
        let place = Place::find()
            .map_err(|(message, hint)| refusal(project.as_str(), Code::IoError, message, hint))?;
        let name = match opening {
            Some("") => project.clone(),
            Some(scene) => Name::default_for(Path::new(&cwd), Some(Path::new(scene))),
            None => last_opened(&place, &project).unwrap_or_else(|| project.clone()),
        };
        // A scene's own session is named in every hint, as `--session` is.
        let own = name != project;
        let mut client = Client::named(name, own, place, cwd)?;
        client.project = Some(project);
        Ok(client)
    }

    /// What a command that answered leaves for the next: `open` of a scene's own session
    /// makes it the one later commands here reach, and `open` of the project's scene, or
    /// `close` of the one they reached, makes it the project's again. When a scene's own
    /// session opens beside the project's session, the line that says so.
    fn after(&self, command: &str, ok: bool) -> Option<String> {
        let project = self.project.as_ref()?;
        if !ok {
            return None;
        }
        let pointer = self.place.state(project).join("last");
        let own = &self.name != project;
        match command {
            "open" => {
                let pointed = if own {
                    self.place
                        .ensure(project)
                        .ok()
                        .and_then(|_| fs::write(&pointer, format!("{}\n", self.name)).ok())
                        .is_some()
                } else {
                    let _ = fs::remove_file(&pointer);
                    true
                };
                let beside = self.beside();
                if !pointed || beside.is_empty() {
                    return None;
                }
                let listed: Vec<String> = beside.iter().map(|name| format!("`{name}`")).collect();
                let whose = if own {
                    format!("this scene has its own session, `{}`", self.name)
                } else {
                    format!("this scene opens in the project's session, `{}`", self.name)
                };
                let other = match beside.as_slice() {
                    [one] => format!("`--session {one}` reaches the other"),
                    _ => "`--session <name>` reaches another".to_string(),
                };
                Some(format!(
                    "{whose}, beside {}; commands here reach `{}` until another scene opens, and {other}",
                    listed.join(" and "),
                    self.name
                ))
            }
            "close" => {
                let _ = fs::remove_file(&pointer);
                None
            }
            _ => None,
        }
    }

    /// After an `open` that was refused, the line that names the scene the next command here
    /// reaches, which was open before. `None` when none is.
    fn still_open(&self) -> Option<String> {
        let name = match &self.project {
            Some(project) => last_opened(&self.place, project).unwrap_or_else(|| project.clone()),
            None => self.name.clone(),
        };
        if !self.place.runs(&name) {
            return None;
        }
        let scene = fs::read_to_string(self.place.scene(&name)).ok()?;
        let scene = Path::new(scene.trim_end_matches('\n'));
        let shown = daemon::relative(Path::new(&self.cwd), scene);
        Some(format!("`{}` is still open as before", shown.display()))
    }

    /// Every other session of this project that runs: the project's own and each scene's.
    fn beside(&self) -> Vec<Name> {
        let project = self.project_dir();
        let Ok(names) = self.place.names() else {
            return Vec::new();
        };
        names
            .into_iter()
            .filter(|name| name != &self.name)
            .filter(|name| self.place.runs(name))
            .filter(|name| self.in_project(name, &project) == Some(true))
            .collect()
    }

    /// The project folder of the folder this command runs in, every link resolved.
    fn project_dir(&self) -> PathBuf {
        let project = place::project_folder(Path::new(&self.cwd));
        project
            .canonicalize()
            .unwrap_or_else(|_| project.to_path_buf())
    }

    /// Whether the scene session `name` runs is in the project at `project`: the project
    /// folder found above the scene is that one. A project nested in another, with its own
    /// `orbe.jsonc`, is a project apart. `None` when the session names no scene. A session a
    /// person named is in the project its name counts in, whichever scene it runs.
    fn in_project(&self, name: &Name, project: &Path) -> Option<bool> {
        if let Some(ours) = name.is_of(project) {
            return Some(ours);
        }
        let scene = fs::read_to_string(self.place.scene(name)).ok()?;
        let scene = Path::new(scene.trim_end_matches('\n'));
        let folder = place::project_folder(scene.parent()?);
        let folder = folder
            .canonicalize()
            .unwrap_or_else(|_| folder.to_path_buf());
        Some(folder == project)
    }

    fn named(name: Name, flagged: bool, place: Place, cwd: String) -> Result<Client, Refusal> {
        let socket = place
            .socket(&name)
            .map_err(|(message, hint)| refusal(name.as_str(), Code::IoError, message, hint))?;
        Ok(Client {
            name,
            flagged,
            project: None,
            place,
            socket,
            cwd,
            chip_time: false,
        })
    }

    fn refuse(&self, code: Code, message: impl Into<String>, hint: impl Into<String>) -> Refusal {
        refusal(self.name.as_str(), code, message, hint)
    }

    fn run(&self, spec: &Spec, invocation: &Invocation) -> Result<Done, Refusal> {
        let out = invocation.out.as_deref();
        let command = match spec.command(&invocation.words, Path::new("")) {
            Ok(command) => command,
            Err(message) => return Err(self.usage(Error::new(Code::Usage, message, ""))),
        };
        let command = match command {
            Command::Get(r) if out.is_some() => Command::GetPixels(r),
            command
                if out.is_some()
                    && !matches!(
                        command,
                        Command::GetSerial(_) | Command::GetFile { .. } | Command::Step(_)
                    ) =>
            {
                return Err(self.usage(Error::new(
                    Code::Usage,
                    NO_OUT,
                    "use `get <screen> --out <file>.png`, `get serial --out <file>` or `get @sd.card --out <folder>`",
                )));
            }
            command => command,
        };
        match command {
            Command::Close => self.close(),
            Command::Open(_) => self.open(command).map(Done::Reply),
            _ => match self.find()? {
                Found::Listening(stream) => {
                    let ask = match out {
                        Some(out) => Ask::Out {
                            command,
                            out: out.into(),
                            screen: invocation.screen.clone(),
                        },
                        None => Ask::Run(Ok(command)),
                    };
                    self.send(stream, ask).map(Done::Reply)
                }
                Found::Missing => Err(self.no_session()),
                Found::Stale => Err(self.stale_session()),
            },
        }
    }

    fn find(&self) -> Result<Found, Refusal> {
        let shown = self.socket.display();
        let meta = match fs::symlink_metadata(&self.socket) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Found::Missing);
            }
            Err(error) => {
                return Err(self.refuse(
                    Code::IoError,
                    format!("cannot read {shown}: {error}"),
                    "",
                ));
            }
        };
        if !meta.file_type().is_socket() {
            let (what, remove) = what_is(&meta);
            return Err(self.refuse(
                Code::IoError,
                format!(
                    "{shown} is {what}, not the socket of session `{}`",
                    self.name
                ),
                format!("remove it with `{remove} {shown}`"),
            ));
        }
        match UnixStream::connect(&self.socket) {
            Ok(stream) => Ok(Found::Listening(stream)),
            Err(error) => match error.kind() {
                std::io::ErrorKind::ConnectionRefused => Ok(Found::Stale),
                std::io::ErrorKind::NotFound => Ok(Found::Missing),
                _ => Err(self.refuse(
                    Code::IoError,
                    format!("cannot reach session `{}` at {shown}: {error}", self.name),
                    "",
                )),
            },
        }
    }

    /// `open` to the session's process, starting one when none listens. When the process it
    /// reached ends before it answers, it starts again.
    fn open(&self, command: Command) -> Result<Box<Reply>, Refusal> {
        // Only a session that was already dead when this open began is "previous". A socket
        // this open's own process left is the attempt that just died.
        let mut began = false;
        let mut recovered = None;
        for _ in 1..=TRIES {
            let answered = match self.find()? {
                Found::Listening(stream) => self.send(stream, Ask::Run(Ok(command.clone()))),
                stale @ (Found::Missing | Found::Stale) => {
                    if matches!(stale, Found::Stale) && !began {
                        recovered = Some(self.preserve_crash());
                    }
                    began = true;
                    self.start()
                        .and_then(|stream| self.send_started(stream, Ask::Run(Ok(command.clone()))))
                }
            };
            match answered {
                Err(refused)
                    if matches!(refused.error.code, Code::NoSession | Code::SessionCrashed) => {}
                answered => return self.with_crash(answered, recovered),
            }
        }
        // The last attempt's output, when it wrote any. An earlier crash stays the file the
        // previous-session note names; this one is a different pid's.
        let hint = self
            .preserve_crash()
            .map(|log| format!("its last output is in {}", log.display()))
            .unwrap_or_default();
        self.with_crash(
            Err(self.refuse(
                Code::SessionCrashed,
                format!(
                    "the process of session `{}` ended before it answered `open`, {TRIES} times",
                    self.name
                ),
                hint,
            )),
            recovered,
        )
    }

    /// Ends the session: `close` to its process, or, for a socket a crashed process left, the
    /// socket and the other runtime files removed. Output that process left stays as
    /// `<pid>.crashed`. A process that ends before it answers `close`, as one whose engine is
    /// stuck does, has ended the session too, and its files go the same way.
    fn close(&self) -> Result<Done, Refusal> {
        match self.find()? {
            Found::Listening(stream) => match self.send(stream, Ask::Run(Ok(Command::Close))) {
                Err(refused)
                    if refused.error.code == Code::SessionCrashed && self.process_ended() =>
                {
                    let log = self.dead_files()?;
                    Ok(Done::Stale(Stale {
                        session: self.name.clone(),
                        log,
                    }))
                }
                answered => answered.map(Done::Reply),
            },
            Found::Missing => Err(self.no_session()),
            Found::Stale => {
                let log = self.dead_files()?;
                Ok(Done::Stale(Stale {
                    session: self.name.clone(),
                    log,
                }))
            }
        }
    }

    /// A usage error, with the session's time and state from its process when one answers
    /// within a second.
    fn usage(&self, error: Error) -> Refusal {
        let at = match self.find() {
            Ok(Found::Listening(stream)) => {
                if let Err(refused) = self.refuse_other_version() {
                    return refused;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                match self.send(stream, Ask::Run(Err(error.clone()))) {
                    Ok(reply) => Some((reply.t_ps, reply.state)),
                    Err(refused) if refused.error.code == Code::NoSession => refused.at,
                    Err(_) => None,
                }
            }
            Ok(Found::Missing) => Some((0, State::Closed)),
            _ => None,
        };
        Refusal {
            session: self.name.as_str().into(),
            error,
            at,
            previous_crash: None,
        }
    }

    /// Starts the session's process, detached in its own process group so a terminal's Ctrl-C
    /// reaches only the client, and waits for it to listen. Stderr is a pipe until the process
    /// opens its own log, so a failure before that is still visible.
    fn start(&self) -> Result<UnixStream, Refusal> {
        self.refuse_bad_log()?;
        let spawned = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .args(["daemon", &format!("--session={}", self.name.state())])
                .current_dir("/")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .process_group(0)
                .spawn()
        });
        let mut child = spawned.map_err(|error| {
            self.refuse(
                Code::IoError,
                format!("cannot start the session process: {error}"),
                "",
            )
        })?;
        let mut stderr = child.stderr.take();
        let mut lost = false;
        let wait = listen_wait();
        for _ in 0..wait.as_millis() / POLL.as_millis() {
            if let Ok(Some(status)) = child.try_wait() {
                let err = read_stderr(&mut stderr);
                if status.code() == Some(i32::from(orbe_session::EXIT_LOST)) {
                    lost = true;
                } else if status.success() {
                    return Err(self.no_session());
                } else {
                    return Err(self.failed_start(
                        format!("the session process exited ({status}) before it listened"),
                        &err,
                    ));
                }
            }
            if let Ok(Found::Listening(stream)) = self.find() {
                return Ok(stream);
            }
            // The process that held the lock ended before it listened, so `open` starts again.
            if lost && !daemon::locked(&self.place.lock(&self.name)) {
                return Err(self.no_session());
            }
            std::thread::sleep(POLL);
        }
        let _ = child.kill();
        let _ = child.wait();
        let err = read_stderr(&mut stderr);
        let what = if lost {
            "lost the session and no listener appeared"
        } else {
            "did not listen"
        };
        let message = format!("the session process {what} within {} s", wait.as_secs());
        Err(self.failed_start(message, &err))
    }

    /// Anything but a file where the session log goes is refused before a process starts.
    fn refuse_bad_log(&self) -> Result<(), Refusal> {
        let log = self.place.log(&self.name);
        let Ok(meta) = fs::symlink_metadata(&log) else {
            return Ok(());
        };
        if meta.is_file() {
            return Ok(());
        }
        let shown = log.display();
        let (what, remove) = what_is(&meta);
        Err(self.refuse(
            Code::IoError,
            format!("{shown} is {what}, not the log of session `{}`", self.name),
            format!("remove it with `{remove} {shown}`"),
        ))
    }

    /// A start that failed. Its log stays, named in the hint, only when it holds output.
    /// Otherwise the process's own stderr, from before it opened the log, is the hint.
    fn failed_start(&self, message: String, stderr: &str) -> Refusal {
        let log = self.place.log(&self.name);
        let hint = if place::holds_output(&log) {
            format!("its output is in {}", log.display())
        } else {
            stderr.trim().to_string()
        };
        self.refuse(Code::IoError, message, hint)
    }

    /// Asks the session's process for the page's address. A relative `ORBE_VIEWER_DIR` starts
    /// from this folder. A session that has no page to serve stays open, so the hint says so. A
    /// refusal from this side, such as `no_session`, means it may not be open.
    fn page(&self) -> Result<Box<Reply>, Refusal> {
        let page = std::env::var_os(page::FOLDER)
            .filter(|dir| !dir.is_empty())
            .map(|dir| Path::new(&self.cwd).join(dir));
        let mut shown = match self.find()? {
            Found::Listening(stream) => self.send(stream, Ask::Show { page }),
            Found::Missing => Err(self.no_session()),
            Found::Stale => Err(self.stale_session()),
        }?;
        if let Some(error) = &mut shown.error {
            let flag = self.session_flag();
            let open = format!(
                "the session stays open, so run `orbe open --headed{flag}` to try again, or `orbe close{flag}` to end it"
            );
            error.hint = match error.hint.as_str() {
                "" => open,
                hint => format!("{hint}; {open}"),
            };
        }
        Ok(shown)
    }

    /// A `no_session` reply, from a process with no scene yet or one that is ending, becomes
    /// the client's own, and a hint to `open` again names the shell command.
    fn send(&self, stream: UnixStream, ask: Ask) -> Result<Box<Reply>, Refusal> {
        if !matches!(&ask, Ask::Run(Ok(Command::Close))) {
            self.refuse_other_version()?;
        }
        self.dispatch(stream, ask, true)
    }

    /// `send` for the process this client just started. Its version file may still name the
    /// session it replaced. This does not park a crash log: `open` parks one for a session
    /// that was already dead, and parks this process's output only when that leaves the
    /// earlier one in place.
    fn send_started(&self, stream: UnixStream, ask: Ask) -> Result<Box<Reply>, Refusal> {
        self.dispatch(stream, ask, false)
    }

    fn dispatch(&self, stream: UnixStream, ask: Ask, park: bool) -> Result<Box<Reply>, Refusal> {
        arm_ctrlc(&stream);
        #[cfg(debug_assertions)]
        let stop = matches!(ask, Ask::Run(Ok(Command::Open(_))))
            .then(|| std::env::var("ORBE_TEST_STOP").ok())
            .flatten();
        #[cfg(not(debug_assertions))]
        let stop: Option<String> = None;
        #[cfg(debug_assertions)]
        let step_budget = steps(&ask)
            .then(|| std::env::var("ORBE_TEST_STEP_BUDGET").ok())
            .flatten();
        #[cfg(not(debug_assertions))]
        let step_budget: Option<String> = None;
        let request = Request {
            cwd: self.cwd.clone(),
            ask,
            stop,
            step_budget,
            chip_time: self.chip_time,
        };
        let deadline = reply_deadline(&request.ask);
        // What goes on with the film and the list, for the hint of a step that ran too long.
        let mut flags = match &request.ask {
            Ask::Out { out, screen, .. } => {
                let out = orbe_scene::shell_word(&out.display().to_string());
                let screen = screen.as_ref().map(|r| format!(" --screen {r}"));
                format!(" --out {out}{}", screen.unwrap_or_default())
            }
            _ => String::new(),
        };
        if request.chip_time {
            flags.push_str(" --chip-time");
        }
        let mut wire = serde_json::to_string(&request).map_err(|error| {
            self.refuse(
                Code::IoError,
                format!("cannot write the request: {error}"),
                "",
            )
        })?;
        wire.push('\n');
        let pid = self.place.read_pid(&self.name);
        (&stream)
            .write_all(wire.as_bytes())
            .map_err(|_| self.unanswered(park))?;
        let line = match read_reply(&stream, deadline, || self.process_dead()) {
            Ok(line) => {
                // A process removes its pid file just before it answers its last command, a
                // `close` or a failed first `open`, and then still says goodbye to its viewers.
                // The command returns once that process has ended, so nothing a user runs next
                // finds it, or its lock, still there.
                if let Some(pid) = pid
                    && self.place.read_pid(&self.name) != Some(pid)
                {
                    Self::ends_within(pid, ENDING);
                }
                line
            }
            Err(ReadEnd::TimedOut) => return Err(self.no_answer(deadline)),
            Err(ReadEnd::TooLong) => {
                return Err(self.refuse(
                    Code::IoError,
                    format!(
                        "session `{}` sent a reply longer than {} MiB, which orbe does not read",
                        self.name,
                        LINE >> 20
                    ),
                    "ask for less, such as one part with `orbe get @<part>` instead of everything",
                ));
            }
            Err(ReadEnd::Closed) => return Err(self.unanswered(park)),
        };
        let mut reply = serde_json::from_str::<Box<Reply>>(&line).map_err(|error| {
            self.refuse(
                Code::IoError,
                format!("the session process sent a reply this orbe cannot read: {error}"),
                format!(
                    "run `orbe close{}`, then open the session again",
                    self.session_flag()
                ),
            )
        })?;
        if let Some(error) = &mut reply.error {
            match error.code {
                Code::NoSession => return Err(self.no_session()),
                Code::Ended => error.hint = self.open_hint("to start again"),
                Code::StepTimeout => {
                    if let Some((before, after)) = error.hint.rsplit_once("` to ") {
                        let session = self.session_flag();
                        error.hint = format!("{before}{flags}{session}` to {after}");
                    }
                }
                Code::Cancelled if error.message.starts_with("the session was closed at ") => {
                    error.hint = self.open_hint("to start it again");
                }
                Code::Stopped => {
                    error.hint = error.hint.replacen(
                        "`get`",
                        &format!("`orbe get{}`", self.session_flag()),
                        1,
                    );
                }
                Code::Faulted if error.hint.starts_with("run `get`") => {
                    error.hint = format!(
                        "run `orbe get{}` to see the diagnostics, fix the scene or firmware, then {}",
                        self.session_flag(),
                        self.open_hint("again")
                    );
                }
                _ => {}
            }
        }
        Ok(reply)
    }

    fn no_session(&self) -> Refusal {
        let mut message = format!("no session `{}` is running", self.name);
        let mut hint = self.open_hint("to start it");
        let elsewhere = self.elsewhere();
        if !elsewhere.is_empty() {
            let folders = elsewhere.join(" and ");
            message.push_str(&format!(" in this project; one runs in {folders}"));
            let open = self.open_hint("to start one here");
            hint = format!("run the command there to reach it, or {open}");
        }
        Refusal {
            at: Some((0, State::Closed)),
            ..self.refuse(Code::NoSession, message, hint)
        }
    }

    /// The folders of the other projects where a session of this name runs.
    fn elsewhere(&self) -> Vec<String> {
        let names = self.place.names().unwrap_or_default().into_iter();
        names
            .filter(|name| name.as_str() == self.name.as_str() && name != &self.name)
            .filter(|name| self.place.runs(name))
            .filter_map(|name| self.place.project_of(&name))
            .collect()
    }

    /// A process that is alive and did not answer within `waited`. A run that finishes no slice
    /// holds every answer off. The process writes to its log when the machine starves that run,
    /// and ends itself when it is stuck. So the log says why a process still alive here has not
    /// answered, when the machine starved it.
    fn no_answer(&self, waited: Duration) -> Refusal {
        let log = self.place.log(&self.name);
        let said = fs::read_to_string(&log).ok().and_then(|text| {
            text.lines().rev().find_map(|line| {
                line.split_once("` waits for the processor: ")
                    .map(|(_, why)| why.to_string())
            })
        });
        let message = match said {
            Some(why) => format!(
                "session `{}` did not answer in {} s, as it waits for the processor: {why}",
                self.name,
                waited.as_secs()
            ),
            None => format!(
                "session `{}` did not answer in {} s",
                self.name,
                waited.as_secs()
            ),
        };
        self.refuse(
            Code::IoError,
            message,
            format!(
                "ask again once it finishes its slice, or run `orbe close{}` to end it; its log is {}",
                self.session_flag(),
                log.display()
            ),
        )
    }

    /// A connection that ended with no reply: the process it reached ended before it answered.
    /// A socket that still answers after `DYING` looks is a new process's, which the command
    /// never reached.
    fn unanswered(&self, park: bool) -> Refusal {
        for _ in 0..=DYING {
            match self.find() {
                Ok(Found::Listening(_)) => std::thread::sleep(POLL),
                Ok(Found::Missing | Found::Stale) => {
                    return self.crashed_parked("ended before it answered", park);
                }
                Err(refused) => return refused,
            }
        }
        self.refuse(
            Code::SessionCrashed,
            format!(
                "the process of session `{name}` ended before it answered; a new session `{name}` is running",
                name = self.name
            ),
            format!("run `orbe get{}` to see it", self.session_flag()),
        )
    }

    /// The session's process is gone. `park` keeps a nonempty log as `<pid>.crashed` and names
    /// it. A retry of `open` passes false so this attempt's log stays for the attempt that
    /// follows to keep, and an earlier crash file is left where it is.
    fn crashed_parked(&self, how: &str, park: bool) -> Refusal {
        let log = if park { self.preserve_crash() } else { None };
        self.crash_refusal(how, log)
    }

    fn crash_refusal(&self, how: &str, log: Option<PathBuf>) -> Refusal {
        let mut hint = self.open_hint("to start it again");
        if let Some(log) = log {
            hint.push_str(&format!("; its last output is in {}", log.display()));
        }
        self.refuse(
            Code::SessionCrashed,
            format!("the process of session `{}` {how}", self.name),
            hint,
        )
    }

    /// The pid in the pid file is not a live process. No pid file is a process that has gone.
    fn process_dead(&self) -> bool {
        match self.place.read_pid(&self.name) {
            Some(pid) => !place::pid_alive(pid),
            None => true,
        }
    }

    /// The process has ended, or ends within the wait [`Self::exited`] gives it. Its socket and
    /// connections close before it becomes a zombie, so one look just after can find it alive.
    fn process_ended(&self) -> bool {
        self.place.read_pid(&self.name).is_none_or(Self::exited)
    }

    /// Renames a dead session's nonempty log to `<pid>.crashed` before a new process truncates
    /// it. An empty log names nothing, and neither does an older pid's crash file. A live
    /// process keeps its log. The socket closes before `/proc` shows the process as a zombie,
    /// so a pid that still looks alive is given a moment to exit.
    fn preserve_crash(&self) -> Option<PathBuf> {
        let pid = self.place.read_pid(&self.name)?;
        // A process that panicked wrote its crash file before it began to exit. A busy machine
        // can take longer than any wait to end it, and the file is already whole.
        let crash = self.place.crashed(&self.name, pid);
        if place::holds_output(&crash) {
            return Some(crash);
        }
        if !Self::ends_within(pid, CRASH_LOOKS) {
            return None;
        }
        if crash.exists() {
            return place::holds_output(&crash).then_some(crash);
        }
        let log = self.place.log(&self.name);
        if !place::holds_output(&log) {
            return None;
        }
        fs::rename(&log, &crash).ok()?;
        place::holds_output(&crash).then_some(crash)
    }

    /// `pid` has exited. A process that is still alive after the wait is running.
    fn exited(pid: u32) -> bool {
        Self::ends_within(pid, 100)
    }

    /// `pid` has exited, looked at every 2 ms, `looks` times at most.
    fn ends_within(pid: u32, looks: u32) -> bool {
        for _ in 0..looks {
            if !place::pid_alive(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        !place::pid_alive(pid)
    }

    /// A socket nothing answers on. A process that is still alive is reported and left in
    /// place. A process that has ended loses its runtime files, the same way `close` removes
    /// them, and the error names the log when that log is kept.
    fn stale_session(&self) -> Refusal {
        match self.dead_files() {
            Ok(log) => self.crash_refusal("ended without closing", log),
            Err(refused) => refused,
        }
    }

    /// The runtime files of a dead session, removed. `Err` is a process that is still alive,
    /// reported as `session_crashed` and left in place, or a file that could not be removed.
    fn dead_files(&self) -> Result<Option<PathBuf>, Refusal> {
        if !self.process_ended() {
            return Err(self.crash_refusal("ended without closing", None));
        }
        self.remove_dead()
    }

    /// Removes the runtime files of a session whose process has ended. `<pid>.crashed` stays.
    /// A log that holds output is kept as that file. The directory goes when nothing remains.
    fn remove_dead(&self) -> Result<Option<PathBuf>, Refusal> {
        let crash = self.preserve_crash();
        for path in [
            self.socket.clone(),
            self.place.pid(&self.name),
            self.place.log(&self.name),
            self.place.version(&self.name),
            self.place.scene(&self.name),
            self.place.project(&self.name),
            self.place.lock(&self.name),
        ] {
            if let Err(error) = fs::remove_file(&path)
                && error.kind() != ErrorKind::NotFound
            {
                return Err(self.refuse(
                    Code::IoError,
                    format!("cannot remove {}: {error}", path.display()),
                    "",
                ));
            }
        }
        let state = self.place.state(&self.name);
        if fs::read_dir(&state).is_ok_and(|mut entries| entries.next().is_none()) {
            let _ = fs::remove_dir(&state);
        }
        Ok(crash)
    }

    /// A live session another version started. `close` is the way off it, so `close` does
    /// not ask. A missing file is this version: a process writes the file as it binds.
    fn refuse_other_version(&self) -> Result<(), Refusal> {
        let path = self.place.version(&self.name);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(self.refuse(
                    Code::IoError,
                    format!("cannot read {}: {error}", path.display()),
                    "",
                ));
            }
        };
        let version = text.trim();
        if version.is_empty() || version == env!("CARGO_PKG_VERSION") {
            return Ok(());
        }
        Err(self.refuse(
            Code::VersionMismatch,
            format!("session `{}` runs orbe {version}", self.name),
            format!("run `orbe close{}`", self.session_flag()),
        ))
    }

    /// The open that found a stale session says so, whether the open then succeeds or is refused.
    fn with_crash(
        &self,
        answered: Result<Box<Reply>, Refusal>,
        recovered: Option<Option<PathBuf>>,
    ) -> Result<Box<Reply>, Refusal> {
        let Some(path) = recovered else {
            return answered;
        };
        let note = match path {
            Some(path) => {
                format!(
                    "the previous session crashed; its last output is in {}",
                    path.display()
                )
            }
            None => "the previous session crashed".into(),
        };
        match answered {
            Ok(mut reply) => {
                reply.previous_crash = Some(note);
                Ok(reply)
            }
            Err(mut refused) => {
                refused.previous_crash = Some(note.into());
                Err(refused)
            }
        }
    }

    fn session_flag(&self) -> String {
        if self.flagged {
            format!(" --session {}", self.name)
        } else {
            String::new()
        }
    }

    /// The `orbe open` that starts this session from this folder: the scene.jsonc of the
    /// project `orbe.jsonc` marks, or with none, the nearest scene.jsonc here or above. With
    /// none, one with a path to fill in.
    fn open_hint(&self, purpose: &str) -> String {
        let session = self.session_flag();
        let cwd = Path::new(&self.cwd);
        let scene_in = |dir: &Path| dir.join("scene.jsonc").is_file();
        let root = cwd
            .ancestors()
            .position(|dir| dir.join(orbe_scene::PROJECT_FILE).is_file());
        let found = match root {
            Some(up) => cwd
                .ancestors()
                .nth(up)
                .filter(|dir| scene_in(dir))
                .map(|_| up),
            None => cwd.ancestors().position(scene_in),
        };
        match (found, root) {
            (Some(0), _) => format!("run `orbe open{session}` {purpose}"),
            (Some(up), _) => format!(
                "run `orbe open {}scene.jsonc{session}` {purpose}",
                "../".repeat(up)
            ),
            (None, Some(_)) => format!(
                "run `orbe open path/to/scene.jsonc{session}` {purpose}; the project's folder, the one with orbe.jsonc, holds no scene.jsonc"
            ),
            (None, None) => format!(
                "run `orbe open path/to/scene.jsonc{session}` {purpose}; no scene.jsonc is in this folder or above"
            ),
        }
    }

    /// Closes every session of this project, whichever version started it, and removes what a
    /// process that ended left. A process with no scene is left to end on its own. A live
    /// session whose scene is in another project stays open, and the second list names it.
    fn close_all(&self) -> Result<Closed, Refusal> {
        let names = self.place.names().map_err(|error| {
            self.refuse(
                Code::IoError,
                format!("cannot list the sessions: {error}"),
                "",
            )
        })?;
        let project = self.project_dir();
        let (ours, others): (Vec<Name>, Vec<Name>) = names.into_iter().partition(|name| {
            let elsewhere = self.in_project(name, &project) == Some(false);
            !elsewhere || !self.place.runs(name)
        });
        let with_folder = |name: Name| {
            let folder = self.place.project_of(&name);
            (name, folder)
        };
        let others = others.into_iter().map(with_folder).collect();
        let closed = ours
            .into_iter()
            .map(|name| {
                let client = Client::named(name, true, self.place.clone(), self.cwd.clone())?;
                match client.close() {
                    Err(refused) if refused.error.code == Code::NoSession => {
                        Ok(Done::Unopened(client.name))
                    }
                    closed => closed,
                }
            })
            .collect();
        Ok(Closed { closed, others })
    }
}

/// One Ctrl-C handler for the process. The first press stops the command in flight. The
/// second exits 130.
fn arm_ctrlc(stream: &UnixStream) {
    if let Ok(cloned) = stream.try_clone()
        && let Ok(mut slot) = HANGUP.lock()
    {
        *slot = Some(cloned);
    }
    CTRLC.call_once(|| {
        let _ = ctrlc::set_handler(|| {
            static PRESSED: AtomicBool = AtomicBool::new(false);
            if PRESSED.swap(true, Ordering::Relaxed) {
                std::process::exit(i32::from(crate::log::end(130)));
            }
            if let Ok(slot) = HANGUP.lock()
                && let Some(stream) = slot.as_ref()
            {
                let _ = stream.shutdown(Shutdown::Write);
            }
        });
    });
}

static CTRLC: Once = Once::new();
static HANGUP: Mutex<Option<UnixStream>> = Mutex::new(None);

enum ReadEnd {
    TimedOut,
    Closed,
    /// The reply passed [`LINE`].
    TooLong,
}

/// Reads one reply line. Each wait is a second. A dead session process ends the wait. `step`
/// may run up to its wall-time budget plus slack; `play` has no such bound, and a dead process
/// still ends it.
#[expect(
    clippy::disallowed_methods,
    reason = "a read ends when its deadline passes"
)]
fn read_reply(
    stream: &UnixStream,
    deadline: Duration,
    dead: impl Fn() -> bool,
) -> Result<String, ReadEnd> {
    let until = Instant::now() + deadline;
    let mut reader = BufReader::new(stream);
    // Bytes, so a character a wait splits stays whole. The read stops one byte past `LINE`, so a
    // longer reply is refused before it is held, whether or not it ends its line.
    let mut line = Vec::new();
    loop {
        if line.len() as u64 > LINE {
            return Err(ReadEnd::TooLong);
        }
        let now = Instant::now();
        if now >= until {
            return Err(ReadEnd::TimedOut);
        }
        let _ = stream.set_read_timeout(Some((until - now).min(Duration::from_secs(1))));
        let room = LINE + 1 - line.len() as u64;
        match (&mut reader).take(room).read_until(b'\n', &mut line) {
            Ok(0) => return Err(ReadEnd::Closed),
            Ok(_) if line.ends_with(b"\n") && line.len() as u64 <= LINE => {
                return Ok(String::from_utf8_lossy(&line).into_owned());
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if dead() {
                    return Err(ReadEnd::Closed);
                }
            }
            Err(_) => return Err(ReadEnd::Closed),
        }
    }
}

/// `LISTEN`, or `ORBE_TEST_LISTEN_WAIT` in a debug build, for a test of a process that never
/// listens.
fn listen_wait() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(wait) = daemon::test_duration("ORBE_TEST_LISTEN_WAIT") {
        return wait;
    }
    LISTEN
}

fn steps(ask: &Ask) -> bool {
    matches!(
        ask,
        Ask::Run(Ok(Command::Step(_)))
            | Ask::Out {
                command: Command::Step(_),
                ..
            }
    )
}

fn reply_deadline(ask: &Ask) -> Duration {
    let slack = Duration::from_secs(30);
    match ask {
        ask if steps(ask) => orbe_session::STEP_BUDGET + slack,
        Ask::Run(Ok(Command::Play)) => Duration::from_secs(24 * 60 * 60),
        Ask::Run(Err(_)) => Duration::from_secs(1),
        Ask::Render(_) => Duration::from_secs(120),
        // Files as large as a card, to a disk of any speed. Ctrl-C ends it, and so does `close`.
        Ask::Out { .. } => Duration::from_secs(24 * 60 * 60),
        _ => Duration::from_secs(30),
    }
}

fn read_stderr(stderr: &mut Option<ChildStderr>) -> String {
    let Some(mut stderr) = stderr.take() else {
        return String::new();
    };
    let mut buf = String::new();
    let _ = stderr.read_to_string(&mut buf);
    buf
}

/// What is at a path that should be a socket or a log, and the `rm` that removes it.
fn what_is(meta: &fs::Metadata) -> (&'static str, &'static str) {
    if meta.is_symlink() {
        ("a symlink", "rm")
    } else if meta.is_dir() {
        ("a folder", "rm -r")
    } else if meta.is_file() {
        ("a file", "rm")
    } else {
        ("a special file", "rm")
    }
}

fn print_all(all: &Closed, json: bool) -> ExitCode {
    let closed = &all.closed;
    let others: Vec<&str> = all.others.iter().map(|(name, _)| name.as_str()).collect();
    let exit = closed
        .iter()
        .map(|c| c.as_ref().map_or_else(Refusal::exit, Done::exit))
        .max()
        .unwrap_or(0);
    if json {
        let sessions: Vec<Value> = closed
            .iter()
            .map(|c| c.as_ref().map_or_else(Refusal::json, Done::json))
            .collect();
        print_json(&json!({ "ok": exit == 0, "data": { "sessions": sessions, "others": others } }));
        return ExitCode::from(exit);
    }
    if closed.is_empty() && others.is_empty() {
        println!("no sessions are running");
    } else if closed.is_empty() {
        println!("no sessions of this project are running");
    }
    for c in closed {
        match c {
            Ok(done) => {
                print!("{}: ", done.session());
                crate::out::line(&done.text());
            }
            Err(refused) => {
                print!("{}: ", refused.session);
                crate::out::line(&refused.reply().text_with(&Show::default()));
            }
        }
    }
    if let Some((first, folder)) = all.others.first() {
        let listed = all.others.iter().map(|(name, folder)| match folder {
            Some(folder) => format!("{name} ({folder})"),
            None => name.to_string(),
        });
        let listed: Vec<String> = listed.collect();
        let at = folder.as_ref().map(|folder| format!(" in {folder}"));
        println!(
            "still open in other projects: {}; close one with `orbe close --session {first}`{}",
            listed.join(", "),
            at.unwrap_or_default()
        );
    }
    ExitCode::from(exit)
}

fn print_json(value: &Value) {
    crate::out::json(value);
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::thread;
    use std::time::Duration;

    use super::{LINE, ReadEnd, read_reply};

    /// Writes `reply` from another thread, which then hangs up, and reads it back as a client
    /// does.
    fn read(reply: Vec<u8>) -> Result<String, ReadEnd> {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let writer = thread::spawn(move || {
            let _ = theirs.write_all(&reply);
        });
        let read = read_reply(&ours, Duration::from_secs(10), || false);
        drop(ours);
        writer.join().unwrap();
        read
    }

    fn line_of(len: u64) -> Vec<u8> {
        let mut line = vec![b'a'; usize::try_from(len - 1).unwrap()];
        line.push(b'\n');
        line
    }

    /// A whole reply over 2 MiB is refused as too long, ended by its newline or not, and one
    /// that fits is read.
    #[test]
    fn a_reply_over_the_limit_is_too_long() {
        assert!(matches!(read(line_of(LINE + 1)), Err(ReadEnd::TooLong)));
        assert!(matches!(
            read(line_of(LINE + 200_000)),
            Err(ReadEnd::TooLong)
        ));
        assert!(matches!(
            read(vec![b'a'; usize::try_from(LINE + 10).unwrap()]),
            Err(ReadEnd::TooLong)
        ));
        assert_eq!(
            read(line_of(LINE)).ok().map(|line| line.len() as u64),
            Some(LINE)
        );
        assert_eq!(read(b"{}\n".to_vec()).ok().as_deref(), Some("{}\n"));
        assert!(matches!(read(b"{}".to_vec()), Err(ReadEnd::Closed)));
    }
}
