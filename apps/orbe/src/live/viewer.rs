//! The session process's viewer listener, which the first request for the page starts on 127.0.0.1 at a
//! random port. It serves the page and the scene's part models over HTTP, and each viewer's
//! WebSocket at `/session`. The page holds no secret, so a `GET` checks only Host. The upgrade
//! checks the token that start made, Host and Origin, once, and is refused when any differs.
//! Nothing here logs a request line, so the token stays out of the session's log.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use orbe_scene::Files;
use tungstenite::handshake::derive_accept_key;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{CloseFrame, Role};
use tungstenite::{Message, WebSocket};

use super::daemon::{Event, wall};
use super::page::Page;

/// The longest request head the listener reads.
const HEAD: usize = 16 * 1024;
/// Headers in one request. A head past `HEAD`, or with more headers than this, is not a request.
const HEADERS: usize = 128;
/// How long the listener waits for a whole request head, and for a viewer to take what it is
/// sent.
const WAIT: Duration = Duration::from_secs(5);
/// The most connections the listener serves at once, page requests and viewers together. It
/// closes any past these at once.
const CONNECTIONS: usize = 32;
/// `accept` fails again at once while the process is out of files, so the listener waits this
/// long instead of spinning.
const BACKOFF: Duration = Duration::from_millis(100);
/// How long a viewer's thread waits for a command before it sends what the session queued.
const POLL: Duration = Duration::from_millis(5);

/// What the session sends one viewer.
pub(super) enum Out {
    /// A scene message or a command's reply, sent in order.
    Text(Arc<str>),
    /// A frame. Of the frames waiting that carry no serial and no network lines, only the
    /// latest is sent. A frame that carries either is sent, so a log split across frames
    /// arrives whole.
    Frame(Arc<str>),
    /// The last message, then the close. `done` hears once both are sent.
    Close(Arc<str>, Sender<()>),
}

/// What a viewer's thread tells the session.
pub(super) enum Viewer {
    Joined(u64, Sender<Out>),
    /// A command's text, as the viewer sent it.
    Command(u64, String),
    Left(u64),
}

/// The part models the page may load, by URL path, such as `/parts/led-5mm/led-5mm.glb` or a
/// Block's own part's `/case/case.glb`, each with the project folder that reads it.
pub(super) type Models = Arc<Mutex<BTreeMap<String, PathBuf>>>;

struct Site {
    page: Page,
    models: Models,
    host: String,
    origin: String,
    token: String,
}

/// Listens, and returns the page's URL with the token in its fragment.
pub(super) fn start(page: Page, models: Models, events: Sender<Event>) -> io::Result<String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let token = token()?;
    let url = format!("http://127.0.0.1:{port}/#t={token}");
    let site = Arc::new(Site {
        page,
        models,
        host: format!("127.0.0.1:{port}"),
        origin: format!("http://127.0.0.1:{port}"),
        token,
    });
    thread::spawn(move || {
        let serving = Arc::new(AtomicUsize::new(0));
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                thread::sleep(BACKOFF);
                continue;
            };
            if serving.load(Ordering::SeqCst) >= CONNECTIONS {
                continue;
            }
            let slot = Slot::take(&serving);
            let (site, events) = (Arc::clone(&site), events.clone());
            thread::spawn(move || {
                serve(stream, &site, &events);
                drop(slot);
            });
        }
    });
    Ok(url)
}

/// One of the listener's connections, given back when dropped: when its thread ends, panics,
/// or never starts.
struct Slot(Arc<AtomicUsize>);

impl Slot {
    fn take(serving: &Arc<AtomicUsize>) -> Self {
        serving.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(serving))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

struct Head {
    method: String,
    path: String,
    query: String,
    /// By lowercase name.
    headers: BTreeMap<String, String>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

enum HeadEnd {
    /// The head is not complete.
    More,
    /// The bytes are not a request head.
    Bad,
    /// The head, and the index where the bytes after it start.
    Ready(Head, usize),
}

/// The request head in `bytes`, when they hold one. Bytes after the head stay unparsed.
fn take_head(bytes: &[u8]) -> HeadEnd {
    let mut slots = [httparse::EMPTY_HEADER; HEADERS];
    let mut request = httparse::Request::new(&mut slots);
    let end = match request.parse(bytes) {
        Ok(httparse::Status::Complete(end)) => end,
        Ok(httparse::Status::Partial) => return HeadEnd::More,
        Err(_) => return HeadEnd::Bad,
    };
    let (Some(method), Some(target)) = (request.method, request.path) else {
        return HeadEnd::Bad;
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut headers = BTreeMap::new();
    for header in request.headers.iter() {
        let Ok(value) = str::from_utf8(header.value) else {
            return HeadEnd::Bad;
        };
        headers.insert(header.name.to_ascii_lowercase(), value.trim().to_string());
    }
    HeadEnd::Ready(
        Head {
            method: method.to_string(),
            path: path.to_string(),
            query: query.to_string(),
            headers,
        },
        end,
    )
}

/// Reads a request head. Bytes after it that arrived in the same read are returned with it,
/// so a WebSocket frame there is still read as a frame.
fn read_head(stream: &mut TcpStream) -> Option<(Head, Vec<u8>)> {
    let until = wall() + WAIT;
    let mut bytes = Vec::new();
    loop {
        match take_head(&bytes) {
            HeadEnd::Ready(head, end) => return Some((head, bytes.split_off(end))),
            HeadEnd::Bad => return None,
            HeadEnd::More => {}
        }
        let left = until.saturating_duration_since(wall());
        if left.is_zero() || bytes.len() >= HEAD {
            return None;
        }
        stream.set_read_timeout(Some(left)).ok()?;
        let start = bytes.len();
        bytes.resize(HEAD, 0);
        let read = stream.read(&mut bytes[start..]).ok()?;
        bytes.truncate(start + read);
        if read == 0 {
            return None;
        }
    }
}

fn serve(mut stream: TcpStream, site: &Site, events: &Sender<Event>) {
    let Some((head, rest)) = read_head(&mut stream) else {
        return;
    };
    if stream.set_write_timeout(Some(WAIT)).is_err() {
        return;
    }
    if head.header("host") != Some(site.host.as_str()) {
        return respond(&mut stream, 403, "text/plain", b"forbidden", false);
    }
    if head.path == "/session" {
        let Some(key) = upgrade_key(&head, site) else {
            return respond(&mut stream, 403, "text/plain", b"forbidden", false);
        };
        let accepted = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            derive_accept_key(key.as_bytes())
        );
        if stream.write_all(accepted.as_bytes()).is_ok() {
            watch(stream, rest, events);
        }
        return;
    }
    let only_head = head.method == "HEAD";
    if head.method != "GET" && !only_head {
        return respond(&mut stream, 405, "text/plain", b"GET only", false);
    }
    let root = site.models.lock().unwrap().get(&head.path).cloned();
    let body = if head.path.starts_with("/parts/") {
        let (id, rel) = head.path["/parts/".len()..]
            .split_once('/')
            .unwrap_or_default();
        root.and_then(|root| orbe_scene::part_file(&Files::disk(), &root, id, rel))
            .map(Cow::Owned)
    } else if let Some(root) = root {
        model_inside(&root, &head.path).map(Cow::Owned)
    } else {
        site.page.get(&head.path)
    };
    match body {
        Some(body) => respond(&mut stream, 200, content_type(&head.path), &body, only_head),
        None => respond(&mut stream, 404, "text/plain", b"not found", only_head),
    }
}

/// The model at the URL path `path` that is a file inside the project folder `root`, such as a
/// Block's own part's `/case/case.glb`. A path with a name that is not plain, or that a link
/// leads out of `root`, is none.
fn model_inside(root: &Path, path: &str) -> Option<Vec<u8>> {
    let rel = Path::new(path.strip_prefix('/')?);
    if !rel
        .components()
        .all(|name| matches!(name, Component::Normal(_)))
    {
        return None;
    }
    Files::disk()
        .read_inside(&root.join(rel), root)
        .ok()
        .flatten()
}

/// The client's `Sec-WebSocket-Key` when the upgrade carries the token, this listener's Host
/// and the page's Origin.
fn upgrade_key<'h>(head: &'h Head, site: &Site) -> Option<&'h str> {
    let token = head
        .query
        .split('&')
        .find_map(|pair| pair.strip_prefix("t="))?;
    let allowed = head.method == "GET"
        && same(token.as_bytes(), site.token.as_bytes())
        && head.header("origin") == Some(site.origin.as_str())
        && head
            .header("upgrade")
            .is_some_and(|u| u.eq_ignore_ascii_case("websocket"))
        && head.header("sec-websocket-version") == Some("13");
    allowed.then(|| head.header("sec-websocket-key")).flatten()
}

/// Compares in time that does not depend on where the bytes differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

fn content_type(path: &str) -> &'static str {
    let name = Path::new(path);
    match name.extension().and_then(|e| e.to_str()) {
        None => "text/html; charset=utf-8",
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("glb") => "model/gltf-binary",
        Some("wasm") => "application/wasm",
        Some("woff2") => "font/woff2",
        Some(_) => "application/octet-stream",
    }
}

fn respond(stream: &mut TcpStream, status: u16, kind: &str, body: &[u8], only_head: bool) {
    let reason = match status {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Method Not Allowed",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    if !only_head {
        let _ = stream.write_all(body);
    }
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// One viewer's WebSocket: what the session queues goes out, and each command goes to the
/// session's queue, until either side closes.
fn watch(stream: TcpStream, rest: Vec<u8>, events: &Sender<Event>) {
    if stream.set_read_timeout(Some(POLL)).is_err() {
        return;
    }
    // Else a small answer waits up to 40 ms for the browser to acknowledge the one before it.
    let _ = stream.set_nodelay(true);
    let mut socket = WebSocket::from_partially_read(stream, rest, Role::Server, None);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (out, queue) = mpsc::channel();
    if events.send(Event::Viewer(Viewer::Joined(id, out))).is_ok() {
        let _ = relay(&mut socket, id, &queue, events);
    }
    let _ = events.send(Event::Viewer(Viewer::Left(id)));
}

fn relay(
    socket: &mut WebSocket<TcpStream>,
    id: u64,
    queue: &Receiver<Out>,
    events: &Sender<Event>,
) -> tungstenite::Result<()> {
    loop {
        let mut frame: Option<Arc<str>> = None;
        for out in queue.try_iter() {
            match out {
                Out::Text(text) => {
                    if let Some(pending) = frame.take() {
                        socket.write(Message::text(&*pending))?;
                    }
                    socket.write(Message::text(&*text))?;
                }
                Out::Frame(text) => {
                    if text.contains("\"serial\":") || text.contains("\"network\":") {
                        if let Some(pending) = frame.take() {
                            socket.write(Message::text(&*pending))?;
                        }
                        socket.write(Message::text(&*text))?;
                    } else {
                        frame = Some(newest(frame.take(), text));
                    }
                }
                Out::Close(last, done) => {
                    if let Some(frame) = frame.take() {
                        socket.write(Message::text(&*frame))?;
                    }
                    socket.write(Message::text(&*last))?;
                    socket.close(Some(CloseFrame {
                        code: CloseCode::Normal,
                        reason: "the session ended".into(),
                    }))?;
                    let flushed = socket.flush();
                    let _ = done.send(());
                    return flushed;
                }
            }
        }
        if let Some(frame) = frame {
            socket.write(Message::text(&*frame))?;
        }
        socket.flush()?;
        match socket.read() {
            Ok(Message::Text(text)) => {
                let event = Event::Viewer(Viewer::Command(id, text.to_string()));
                if events.send(event).is_err() {
                    return Ok(());
                }
            }
            Ok(Message::Close(_)) => {
                while socket.flush().is_ok() {}
                return Ok(());
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(error) => return Err(error),
        }
    }
}

/// `next` in place of `waiting`, a frame not yet written, with each screen's glass from
/// `waiting` where `next` has none. A frame carries only the screens that changed, so the page
/// would keep showing an older glass than the one `waiting` brought. It keeps the currents of
/// `waiting` too where `next` has none over any time, as the frame that ends a step does.
fn newest(waiting: Option<Arc<str>>, next: Arc<str>) -> Arc<str> {
    let carries = |text: &Arc<str>| ["\"screens\":", "\"currents\":"].map(|key| text.contains(key));
    let Some(waiting) = waiting.filter(|text| carries(text).contains(&true)) else {
        return next;
    };
    let (Ok(mut waiting), Ok(mut merged)) = (
        serde_json::from_str::<serde_json::Value>(&waiting),
        serde_json::from_str::<serde_json::Value>(&next),
    ) else {
        return next;
    };
    let Some(frame) = merged.as_object_mut() else {
        return next;
    };
    let mut older = |key| waiting.get_mut(key).map(serde_json::Value::take);
    let over = |currents: &serde_json::Value| currents["over_ps"].as_u64().unwrap_or(0) > 0;
    if let Some(older) = older("currents").filter(over)
        && !frame.get("currents").is_some_and(over)
    {
        frame.insert("currents".into(), older);
    }
    if let Some(older) = older("screens") {
        let screens = frame.entry("screens").or_insert(serde_json::Value::Null);
        match (screens, older) {
            (screens, older) if screens.is_null() => *screens = older,
            (serde_json::Value::Array(newer), serde_json::Value::Array(older)) => {
                for (screen, glass) in newer.iter_mut().zip(older) {
                    if screen.is_null() {
                        *screen = glass;
                    }
                }
            }
            _ => return next,
        }
    }
    merged.to_string().into()
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    use super::*;

    /// A masked client text frame. The server refuses an unmasked one.
    fn client_text(text: &str) -> Vec<u8> {
        let mask = [0x11, 0x22, 0x33, 0x44];
        let mut frame = vec![0x81, 0x80 | u8::try_from(text.len()).unwrap()];
        frame.extend(mask);
        for (i, byte) in text.bytes().enumerate() {
            frame.push(byte ^ mask[i % 4]);
        }
        frame
    }

    /// The response to a GET of `path` from a site that serves `models`.
    fn get(models: BTreeMap<String, PathBuf>, path: &str) -> Vec<u8> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let host = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
        let mut client = TcpStream::connect(&host).unwrap();
        client
            .write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes())
            .unwrap();
        let (server, _) = listener.accept().unwrap();
        let (events, _) = mpsc::channel();
        let site = Site {
            page: Page::Built(&[]),
            models: Arc::new(Mutex::new(models)),
            host,
            origin: "http://127.0.0.1".to_string(),
            token: "abc".to_string(),
        };
        serve(server, &site, &events);
        let mut response = Vec::new();
        client.read_to_end(&mut response).unwrap();
        response
    }

    /// A Block's own part's model is a file in the project the scene names by its URL, such as
    /// `/case/case.glb`. Only a URL the scene names is served, and a link out of the project
    /// or a `..` serves nothing.
    #[test]
    fn a_model_inside_the_project_is_served_by_the_url_the_scene_names() {
        let project = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = project.path().to_path_buf();
        std::fs::create_dir(root.join("case")).unwrap();
        std::fs::write(root.join("case/case.glb"), b"glTF case").unwrap();
        std::fs::write(root.join("case/other.glb"), b"glTF other").unwrap();
        std::fs::write(outside.path().join("secret.glb"), b"glTF secret").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path().join("secret.glb"), root.join("case/out.glb"))
            .unwrap();
        let models = BTreeMap::from(
            ["/case/case.glb", "/case/out.glb", "/case/../case/case.glb"]
                .map(|url| (url.to_string(), root.clone())),
        );
        let served = get(models.clone(), "/case/case.glb");
        assert!(served.starts_with(b"HTTP/1.1 200 OK"));
        assert!(served.ends_with(b"\r\n\r\nglTF case"));
        for url in ["/case/other.glb", "/case/out.glb", "/case/../case/case.glb"] {
            let served = get(models.clone(), url);
            assert!(served.starts_with(b"HTTP/1.1 404 Not Found"), "{url}");
        }
    }

    #[test]
    fn a_request_that_is_not_http_gets_no_response() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = format!("127.0.0.1:{port}");
        let mut client = TcpStream::connect(&host).unwrap();
        client.write_all(b"nope\r\n\r\n").unwrap();
        let (server, _) = listener.accept().unwrap();
        let (events, _) = mpsc::channel();
        let site = Arc::new(Site {
            page: Page::Built(&[]),
            models: Arc::new(Mutex::new(BTreeMap::new())),
            host,
            origin: "http://127.0.0.1".to_string(),
            token: "abc".to_string(),
        });
        let served = thread::spawn(move || serve(server, &site, &events));
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut buf = [0; 8];
        assert_eq!(client.read(&mut buf).unwrap(), 0);
        served.join().unwrap();
    }

    /// The upgrade and the first frame share one write. The session still receives the text.
    #[test]
    fn a_frame_in_the_same_write_as_the_head_is_a_command() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = format!("127.0.0.1:{port}");
        let token = "abc";
        let mut bytes = format!(
            "GET /session?t={token} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
             Upgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .into_bytes();
        bytes.extend(client_text("hi"));

        let mut client = TcpStream::connect(&host).unwrap();
        client.write_all(&bytes).unwrap();
        let (server, _) = listener.accept().unwrap();
        let (events, inbox) = mpsc::channel();
        let site = Arc::new(Site {
            page: Page::Built(&[]),
            models: Arc::new(Mutex::new(BTreeMap::new())),
            host: host.clone(),
            origin: format!("http://{host}"),
            token: token.to_string(),
        });
        let served = thread::spawn(move || serve(server, &site, &events));

        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut response = Vec::new();
        let mut byte = [0];
        while !response.ends_with(b"\r\n\r\n") {
            client.read_exact(&mut byte).unwrap();
            response.push(byte[0]);
        }
        let response = String::from_utf8(response).unwrap();
        assert!(response.starts_with("HTTP/1.1 101"), "{response}");
        assert!(
            response.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
            "{response}"
        );

        let mut command = None;
        let until = wall() + Duration::from_secs(2);
        while wall() < until {
            if let Ok(Event::Viewer(Viewer::Command(_, text))) =
                inbox.recv_timeout(Duration::from_millis(50))
            {
                command = Some(text);
                break;
            }
        }
        drop(client);
        served.join().unwrap();
        assert_eq!(command.as_deref(), Some("hi"));
    }

    /// A frame queued before a reply goes out before it.
    #[test]
    fn a_waiting_frame_goes_out_before_a_later_text() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let host = listener.local_addr().unwrap();
        let client = thread::spawn(move || {
            let stream = TcpStream::connect(host).unwrap();
            let (mut socket, _) =
                tungstenite::client(format!("ws://{host}/session"), stream).unwrap();
            let mut got = Vec::new();
            while let Ok(Message::Text(text)) = socket.read() {
                got.push(text.to_string());
            }
            got
        });
        let (server, _) = listener.accept().unwrap();
        let mut socket = tungstenite::accept(server).unwrap();
        let (out, queue) = mpsc::channel();
        let (done, _heard) = mpsc::channel();
        out.send(Out::Frame("frame".into())).unwrap();
        out.send(Out::Text("reply".into())).unwrap();
        out.send(Out::Close("last".into(), done)).unwrap();
        let (events, _inbox) = mpsc::channel();
        relay(&mut socket, 0, &queue, &events).unwrap();
        drop(socket);
        assert_eq!(client.join().unwrap(), ["frame", "reply", "last"]);
    }

    /// A frame that carries serial or network lines is sent even when a newer frame waits, so
    /// a log split across frames arrives whole. Of the rest, only the newest goes.
    #[test]
    fn a_frame_with_lines_is_never_skipped() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let host = listener.local_addr().unwrap();
        let client = thread::spawn(move || {
            let stream = TcpStream::connect(host).unwrap();
            let (mut socket, _) =
                tungstenite::client(format!("ws://{host}/session"), stream).unwrap();
            let mut got = Vec::new();
            while let Ok(Message::Text(text)) = socket.read() {
                got.push(text.to_string());
            }
            got
        });
        let (server, _) = listener.accept().unwrap();
        let mut socket = tungstenite::accept(server).unwrap();
        let (out, queue) = mpsc::channel();
        let (done, _heard) = mpsc::channel();
        let frames = [
            r#"{"type":"frame","t_ps":1}"#,
            r#"{"type":"frame","t_ps":2,"network":{"from":0,"lines":[]}}"#,
            r#"{"type":"frame","t_ps":3}"#,
            r#"{"type":"frame","t_ps":4,"serial":{"from":0,"text":"a"}}"#,
            r#"{"type":"frame","t_ps":5}"#,
            r#"{"type":"frame","t_ps":6}"#,
        ];
        for frame in frames {
            out.send(Out::Frame(frame.into())).unwrap();
        }
        out.send(Out::Close("last".into(), done)).unwrap();
        let (events, _inbox) = mpsc::channel();
        relay(&mut socket, 0, &queue, &events).unwrap();
        drop(socket);
        assert_eq!(
            client.join().unwrap(),
            [
                frames[0], frames[1], frames[2], frames[3], frames[5], "last"
            ]
        );
    }

    /// Frames queued in one poll go out as the newest, with each screen's newest glass. A frame
    /// carries only the screens that changed, so the page would keep an older glass otherwise.
    #[test]
    fn a_newer_frame_keeps_the_screens_of_the_frames_it_replaces() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let host = listener.local_addr().unwrap();
        let client = thread::spawn(move || {
            let stream = TcpStream::connect(host).unwrap();
            let (mut socket, _) =
                tungstenite::client(format!("ws://{host}/session"), stream).unwrap();
            let mut got = Vec::new();
            while let Ok(Message::Text(text)) = socket.read() {
                got.push(text.to_string());
            }
            got
        });
        let (server, _) = listener.accept().unwrap();
        let mut socket = tungstenite::accept(server).unwrap();
        let (out, queue) = mpsc::channel();
        let (done, _heard) = mpsc::channel();
        for frame in [
            r#"{"type":"frame","t_ps":1,"screens":[{"rgba":"a"},{"rgba":"b"}]}"#,
            r#"{"type":"frame","t_ps":2,"screens":[null,{"rgba":"c"}]}"#,
            r#"{"type":"frame","t_ps":3}"#,
        ] {
            out.send(Out::Frame(frame.into())).unwrap();
        }
        out.send(Out::Close("last".into(), done)).unwrap();
        let (events, _inbox) = mpsc::channel();
        relay(&mut socket, 0, &queue, &events).unwrap();
        drop(socket);
        let got = client.join().unwrap();
        let frames: Vec<serde_json::Value> = got[..got.len() - 1]
            .iter()
            .map(|text| serde_json::from_str(text).unwrap())
            .collect();
        assert_eq!(
            frames,
            [
                serde_json::json!({"type": "frame", "t_ps": 3, "screens": [{"rgba": "a"}, {"rgba": "c"}]})
            ]
        );
        assert_eq!(got.last().map(String::as_str), Some("last"));
    }

    /// The frame that ends a step comes right after the one that carries the step's currents and
    /// covers no time of its own.
    #[test]
    fn currents_over_no_time_never_replace_currents_over_some() {
        let frame = |t: u64, over: Option<u64>| -> Arc<str> {
            let mut frame = serde_json::json!({"type": "frame", "t_ps": t});
            if let Some(over) = over {
                frame["currents"] = serde_json::json!({"over_ps": over, "mean": [t], "rms": [t]});
            }
            frame.to_string().into()
        };
        for (next, kept) in [(None, 1), (Some(0), 1), (Some(5), 2)] {
            let sent = newest(Some(frame(1, Some(9))), frame(2, next));
            let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
            assert_eq!(sent["t_ps"], 2);
            assert_eq!(sent["currents"]["mean"][0], kept, "{next:?}");
        }
    }
}
