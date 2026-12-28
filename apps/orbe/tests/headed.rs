//! The page `orbe open` names: the viewer page and the `/session` WebSocket a live session serves, with a
//! hand-built page folder in `ORBE_VIEWER_DIR` and never a browser.

#![cfg(target_os = "linux")]

use crate::harness;
use crate::live;

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

use harness::{Run, Runtime, gone, wait_until};
use live::{project, ps};

/// A page folder with only an `index.html`.
fn page() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("index.html"), "<p>viewer</p>").unwrap();
    dir
}

/// The page's URL, which ends `orbe get`, with `page` as the page folder.
fn url(runtime: &Runtime, dir: &Path, page: &Path) -> String {
    let output = runtime
        .command(dir, &["get"])
        .env("ORBE_VIEWER_DIR", page)
        .output()
        .unwrap();
    let run = Run::new(output).ok();
    run.stdout.lines().next_back().unwrap().to_string()
}

/// The address, as `127.0.0.1:<port>`, and the token of a URL `orbe get` printed.
fn split(url: &str) -> (String, String) {
    let url = url.trim();
    let (base, token) = url.split_once("/#t=").expect("a URL with a token");
    let host = base.strip_prefix("http://").unwrap().to_string();
    (host, token.to_string())
}

/// One request's response head, as the status line.
fn status(host: &str, request: &str) -> String {
    let mut stream = TcpStream::connect(host).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let response = String::from_utf8_lossy(&response);
    response.lines().next().unwrap_or_default().to_string()
}

/// A WebSocket upgrade request, with the key from RFC 6455's example.
fn upgrade(path: &str, host: &str, origin: &str) -> String {
    format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nUpgrade: websocket\r\n\
         Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n",
    )
}

/// A viewer on the session, past the upgrade.
struct Viewer {
    socket: WebSocket<TcpStream>,
}

impl Viewer {
    fn connect(url: &str) -> Viewer {
        let (host, token) = split(url);
        let mut stream = TcpStream::connect(&host).unwrap();
        let request = upgrade(
            &format!("/session?t={token}"),
            &host,
            &format!("http://{host}"),
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut head = Vec::new();
        let mut byte = [0];
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        assert!(
            head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
            "{head}"
        );
        stream
            .set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        Viewer {
            socket: WebSocket::from_raw_socket(stream, Role::Client, None),
        }
    }

    /// The next message, `None` once the session closed the socket.
    fn next(&mut self) -> Option<Value> {
        for _ in 0..200 {
            match self.socket.read() {
                Ok(Message::Text(text)) => return Some(serde_json::from_str(&text).unwrap()),
                Ok(Message::Close(frame)) => {
                    let frame = frame.expect("a close frame with a reason");
                    assert_eq!(frame.reason.as_str(), "the session ended");
                    return None;
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(tungstenite::Error::ConnectionClosed) => return None,
                Err(e) => panic!("{e}"),
            }
        }
        panic!("no message from the session in 200 reads of 50 ms");
    }

    /// Closes the socket, and waits until the session answered the close.
    fn leave(mut self) {
        let _ = self.socket.close(None);
        for _ in 0..200 {
            match self.socket.read() {
                Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                    return;
                }
                Err(tungstenite::Error::Io(e))
                    if !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    return;
                }
                _ => {}
            }
        }
        panic!("the session did not answer the close in 200 reads of 50 ms");
    }

    /// Messages until one of `kind`, which it returns.
    fn until(&mut self, kind: &str, seen: &mut Vec<Value>) -> Value {
        loop {
            let message = self.next().expect("the session closed first");
            seen.push(message.clone());
            if message["type"] == kind {
                return message;
            }
        }
    }

    fn send(&mut self, message: Value) {
        self.socket
            .send(Message::text(message.to_string()))
            .unwrap();
    }

    /// The reply to one command the viewer sends, keeping what came before it in `seen`.
    fn run(&mut self, id: u64, cmd: &str, r#ref: Option<&str>, seen: &mut Vec<Value>) -> Value {
        let mut message = json!({"id": id, "cmd": cmd});
        if let Some(r#ref) = r#ref {
            message["ref"] = json!(r#ref);
        }
        self.send(message);
        let reply = self.until("reply", seen);
        assert_eq!(reply["id"], id);
        reply["reply"].clone()
    }
}

/// `value` without its `session` field, which differs between two projects.
fn unnamed(mut value: Value) -> Value {
    value.as_object_mut().unwrap().remove("session");
    if let Some(data) = value["data"].as_object_mut() {
        data.retain(|key, _| key != "url" && key != "viewers");
    }
    value
}

fn opened(runtime: &Runtime) -> (TempDir, TempDir, String) {
    let dir = project("open\n");
    let page = page();
    runtime.orbe(dir.path(), &["open"]).ok();
    let url = url(runtime, dir.path(), page.path());
    (dir, page, url)
}

#[test]
fn open_headed_with_no_page_says_the_session_is_open() {
    let runtime = Runtime::new();
    let dir = project("open\n");
    let empty = tempfile::tempdir().unwrap();
    let headed = |json: bool| {
        let mut args = vec!["open", "--headed", "--no-browser"];
        args.extend(json.then_some("--json"));
        let output = runtime
            .command(dir.path(), &args)
            .env("ORBE_VIEWER_DIR", empty.path())
            .output()
            .unwrap();
        Run::new(output)
    };
    let hint = "build the page into that folder, or unset ORBE_VIEWER_DIR; the session stays open, so run `orbe open --headed` to try again, or `orbe close` to end it";

    let text = headed(false);
    assert_eq!(text.code, 3, "{}{}", text.stdout, text.stderr);
    let lines: Vec<&str> = text.stdout.lines().collect();
    assert!(
        lines[0].starts_with("opened scene.jsonc at t=0: "),
        "{}",
        text.stdout
    );
    assert_eq!(
        lines[lines.len() - 2..],
        [
            format!(
                "error[io_error]: ORBE_VIEWER_DIR={} holds no index.html",
                empty.path().display()
            ),
            format!("  hint: {hint}"),
        ]
    );

    let json = headed(true);
    assert_eq!(json.code, 3, "{}{}", json.stdout, json.stderr);
    let envelope = json.json();
    assert_eq!(envelope["ok"], false, "{envelope}");
    assert_eq!(envelope["state"], "paused");
    assert_eq!(envelope["data"]["scene"], "scene.jsonc");
    assert_eq!(envelope["error"]["code"], "io_error");
    assert_eq!(envelope["error"]["hint"], hint);

    // `open` and `get` asked for no page, so with none they print no address and pass.
    for args in [&["get"][..], &["open"]] {
        let run = runtime
            .command(dir.path(), args)
            .env("ORBE_VIEWER_DIR", empty.path())
            .output();
        let run = Run::new(run.unwrap()).ok();
        assert!(!run.stdout.contains("http"), "{}", run.stdout);
        assert_eq!(run.stderr, "", "{args:?}");
    }
    runtime.orbe(dir.path(), &["close"]).ok();
}

#[test]
fn the_server_refuses_a_wrong_token_host_or_origin() {
    let runtime = Runtime::new();
    let (dir, _page, url) = opened(&runtime);
    let (host, token) = split(&url);
    let origin = format!("http://{host}");
    let get = |path: &str, header_host: &str| {
        status(
            &host,
            &format!("GET {path} HTTP/1.1\r\nHost: {header_host}\r\n\r\n"),
        )
    };
    assert_eq!(get("/", &host), "HTTP/1.1 200 OK");
    assert_eq!(get("/", "evil.example"), "HTTP/1.1 403 Forbidden");
    assert_eq!(get("/", "localhost"), "HTTP/1.1 403 Forbidden");
    assert_eq!(
        get("/parts/../scene.jsonc", &host),
        "HTTP/1.1 404 Not Found"
    );
    assert_eq!(get("/parts/led-5mm/led-5mm.glb", &host), "HTTP/1.1 200 OK");

    let last = if token.ends_with('0') { '1' } else { '0' };
    let wrong = format!("{}{last}", &token[..token.len() - 1]);
    for (path, header_host, from) in [
        ("/session".to_string(), host.as_str(), origin.as_str()),
        (format!("/session?t={wrong}"), &host, &origin),
        (format!("/session?t={token}"), "evil.example", &origin),
        (format!("/session?t={token}"), &host, "http://evil.example"),
        (format!("/session?t={token}"), &host, "null"),
    ] {
        assert_eq!(
            status(&host, &upgrade(&path, header_host, from)),
            "HTTP/1.1 403 Forbidden",
            "{path} {header_host} {from}"
        );
    }
    Viewer::connect(&url);
    runtime.orbe(dir.path(), &["close"]).ok();
}

/// Whether the server closed `stream` within `within`, without a response. The extra
/// connection is closed from `accept`, which a busy machine can reach late. `within` is how
/// long this test watches for that close. It is not a deadline the server has.
fn dropped(mut stream: &TcpStream, within: Duration) -> bool {
    stream.set_read_timeout(Some(within)).unwrap();
    matches!(stream.read(&mut [0; 64]), Ok(0))
}

/// The page of a scene in a subfolder of its project loads each model its `scene` message names,
/// as the page of a scene at the top does.
#[test]
fn a_scene_in_a_subfolder_serves_its_parts_models() {
    let runtime = Runtime::new();
    let dir = project("open\n");
    let room = dir.path().join("rooms/kitchen");
    fs::create_dir_all(&room).unwrap();
    let scene = fs::read_to_string(dir.path().join("scene.jsonc")).unwrap();
    let moved = scene.replace("build/button", "../../build/button");
    assert_ne!(scene, moved);
    fs::write(room.join("scene.jsonc"), moved).unwrap();
    fs::write(
        dir.path().join("orbe.jsonc"),
        r#"{ "format": 1, "orbe": "1.0.0", "parts": {} }"#,
    )
    .unwrap();
    let page = page();
    for scene in ["rooms/kitchen/scene.jsonc", "scene.jsonc"] {
        runtime.orbe(dir.path(), &["open", scene]).ok();
        let url = url(&runtime, dir.path(), page.path());
        let (host, _) = split(&url);
        let mut viewer = Viewer::connect(&url);
        let message = viewer.until("scene", &mut Vec::new());
        let models: Vec<&str> = message["parts"]
            .as_object()
            .unwrap()
            .values()
            .filter_map(|part| part["model"].as_str())
            .collect();
        assert!(models.len() >= 4, "{models:?}");
        for model in models {
            let request = format!("GET {model} HTTP/1.1\r\nHost: {host}\r\n\r\n");
            assert_eq!(
                status(&host, &request),
                "HTTP/1.1 200 OK",
                "{scene}: {model}"
            );
        }
        viewer.leave();
        runtime.orbe(dir.path(), &["close"]).ok();
    }
}

#[test]
fn the_server_serves_32_connections_at_once_and_drops_the_rest() {
    let runtime = Runtime::new();
    let (dir, _page, url) = opened(&runtime);
    let (host, _) = split(&url);
    let held: Vec<TcpStream> = (0..32)
        .map(|_| TcpStream::connect(&host).unwrap())
        .collect();
    let over = TcpStream::connect(&host).unwrap();
    assert!(
        dropped(&over, Duration::from_secs(5)),
        "a 33rd connection is closed at once"
    );
    assert!(
        !dropped(&held[31], Duration::from_secs(1)),
        "the 32nd still waits for its request"
    );
    drop(held);
    let get = format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n");
    wait_until("a connection is served again", || {
        status(&host, &get) == "HTTP/1.1 200 OK"
    });
    runtime.orbe(dir.path(), &["close"]).ok();
}

/// Whether `stream` closed within `within`.
fn shut(stream: &mut TcpStream, within: Duration) -> bool {
    stream.set_read_timeout(Some(within)).unwrap();
    let read = stream.read(&mut [0; 64]);
    matches!(&read, Ok(0))
        || read
            .as_ref()
            .is_err_and(|e| e.kind() == ErrorKind::ConnectionReset)
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the clock bounds how long a request head may take"
)]
fn a_request_head_has_5_s_in_all() {
    let runtime = Runtime::new();
    let (dir, _page, url) = opened(&runtime);
    let (host, _) = split(&url);
    let mut slow = TcpStream::connect(&host).unwrap();
    let started = Instant::now();
    for (i, byte) in b"GET ".iter().enumerate() {
        let _ = slow.write_all(&[*byte]);
        // The listener's 5 s starts when it accepts, which can be after this clock. A probe
        // well before 5 s still has to see an open connection. One near the deadline would
        // fail when accept itself was late.
        if started.elapsed() < Duration::from_secs(3) {
            slow.set_read_timeout(Some(Duration::from_millis(50)))
                .unwrap();
            let early = slow.read(&mut [0; 64]);
            assert!(
                early.as_ref().is_err_and(|e| {
                    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
                }),
                "still open before 5 s, after byte {i}: {early:?}"
            );
        }
        std::thread::sleep(Duration::from_millis(1750));
    }
    // The bytes already span more than 5 s. The further wait is only so a late accept can
    // still show the close. A head the listener never cuts off stays open through it.
    let left = Duration::from_secs(10).saturating_sub(started.elapsed());
    assert!(
        shut(&mut slow, left),
        "a byte every 1.75 s is cut off 5 s after the first"
    );
    assert!(
        started.elapsed() >= Duration::from_secs(5),
        "the close arrived before 5 s: {:?}",
        started.elapsed()
    );
    runtime.orbe(dir.path(), &["close"]).ok();
}

/// The CPU time the process has used, in clock ticks: utime plus stime, fields 14 and 15 of
/// `/proc/<pid>/stat`, counted after the `) ` that ends the command name.
fn cpu_ticks(pid: u32) -> u64 {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let fields: Vec<&str> = stat.rsplit(") ").next().unwrap().split(' ').collect();
    fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()
}

#[test]
fn a_listener_out_of_files_waits_instead_of_spinning() {
    let runtime = Runtime::new();
    let (dir, _page, url) = opened(&runtime);
    let (host, _) = split(&url);
    let pid = runtime.daemon();
    let files = fs::read_dir(format!("/proc/{pid}/fd")).unwrap().count();
    let limits = fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
    let soft = limits
        .lines()
        .find_map(|line| line.strip_prefix("Max open files"))
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap()
        .to_string();
    let limit = |soft: &str| {
        let status = std::process::Command::new("prlimit")
            .args(["--pid", &pid.to_string(), &format!("--nofile={soft}:")])
            .status()
            .unwrap();
        assert!(status.success(), "prlimit");
    };
    limit(&files.to_string());
    let waiting: Vec<TcpStream> = (0..3).map(|_| TcpStream::connect(&host).unwrap()).collect();
    std::thread::sleep(Duration::from_millis(200));
    let before = cpu_ticks(pid);
    std::thread::sleep(Duration::from_secs(1));
    let used = cpu_ticks(pid) - before;
    limit(&soft);
    drop(waiting);
    assert!(used < 20, "{used} ticks of CPU in 1 s of failing accepts");
    runtime.orbe(dir.path(), &["close"]).ok();
}

#[test]
fn a_viewer_press_is_a_cli_press() {
    let runtime = Runtime::new();
    let (watched, _page, url) = opened(&runtime);
    let mut viewer = Viewer::connect(&url);
    let mut seen = Vec::new();
    let scene = viewer.until("scene", &mut seen);
    assert_eq!(scene["channels"]["switches"][0], "@btn1");
    let plain = project("open\n");
    runtime.orbe(plain.path(), &["open"]).ok();

    runtime.orbe(watched.path(), &["step", "50ms"]).ok();
    runtime.orbe(plain.path(), &["step", "50ms"]).ok();
    let by_viewer = viewer.run(1, "press", Some("@btn1"), &mut seen);
    let by_cli = runtime
        .orbe(plain.path(), &["press", "@btn1", "--json"])
        .ok()
        .json();
    assert_eq!(unnamed(by_viewer), unnamed(by_cli));

    for args in [
        &["step", "50ms", "--json"][..],
        &["get", "--json"],
        &["get", "@led1", "--json"],
    ] {
        let a = runtime.orbe(watched.path(), args).ok().json();
        let b = runtime.orbe(plain.path(), args).ok().json();
        assert_eq!(unnamed(a), unnamed(b), "{args:?}");
    }

    let refused = viewer.run(2, "step", None, &mut seen);
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["error"]["code"], "usage");
    let no_ref = viewer.run(3, "press", None, &mut seen);
    assert_eq!(no_ref["ok"], false);

    let last = seen.iter().rev().find(|m| m["type"] == "frame").unwrap();
    assert_eq!(
        last["switches"][0], 1,
        "the contact closed after the press landed"
    );
    runtime.orbe(watched.path(), &["close"]).ok();
    runtime.orbe(plain.path(), &["close"]).ok();
}

const LINES: [&str; 7] = [
    "step 100ms",
    "expect @led1 off",
    "press @btn1",
    "step --until @led1 lit --timeout 50ms",
    "expect @nano.D13 high",
    "release @btn1",
    "step 300ms",
];

#[test]
fn a_viewer_watching_a_step_changes_no_reply() {
    let runtime = Runtime::new();
    let (watched, _page, url) = opened(&runtime);
    let mut viewer = Viewer::connect(&url);
    let plain = project("open\n");
    runtime.orbe(plain.path(), &["open"]).ok();

    let mut end = 0;
    for line in LINES {
        let mut args: Vec<&str> = line.split(' ').collect();
        args.push("--json");
        let a = runtime.orbe(watched.path(), &args).ok().json();
        let b = runtime.orbe(plain.path(), &args).ok().json();
        end = ps(&a["t_ms"]);
        assert_eq!(unnamed(a), unnamed(b), "{line}");
    }

    let mut frames = Vec::new();
    while frames.last().map(|f: &Value| f["t_ps"].as_u64().unwrap()) != Some(end) {
        let message = viewer.next().expect("frames until the last step's end");
        if message["type"] == "frame" {
            frames.push(message);
        }
    }
    assert!(
        frames
            .iter()
            .any(|f| f["led_a"][0].as_f64().unwrap() > 0.005),
        "a frame shows led1 lit"
    );
    let seqs: Vec<u64> = frames.iter().map(|f| f["seq"].as_u64().unwrap()).collect();
    assert!(seqs.windows(2).all(|w| w[1] > w[0]), "{seqs:?}");
    runtime.orbe(watched.path(), &["close"]).ok();
    runtime.orbe(plain.path(), &["close"]).ok();
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the clock is the wall the session plays against"
)]
fn play_then_pause_advances_time_at_wall_speed() {
    let runtime = Runtime::new();
    let (dir, _page, url) = opened(&runtime);
    let mut viewer = Viewer::connect(&url);
    // From before `play` answers until after `pause` returns. Simulated time starts inside
    // that interval, when the session takes `play`, and stops when it takes `pause`.
    let started = Instant::now();
    let played = runtime.orbe(dir.path(), &["play"]).ok();
    assert_eq!(played.stdout, "playing from t=0s\n");
    let mut seen = Vec::new();
    let ticked = loop {
        let frame = viewer.until("frame", &mut seen);
        if frame["state"] == "playing" && frame["t_ps"] != 0 {
            break frame["t_ps"].as_u64().unwrap();
        }
    };
    runtime.orbe(dir.path(), &["press", "@btn1"]).ok();
    std::thread::sleep(Duration::from_millis(300));
    let paused = runtime
        .orbe(dir.path(), &["pause", "--json", "--edges"])
        .ok()
        .json();
    let elapsed = started.elapsed();
    assert_eq!(paused["state"], "paused");
    assert_eq!(paused["data"]["playing"], false);
    assert_eq!(
        ps(&paused["data"]["from_ms"]),
        0,
        "the listed stretch is this play, from t=0: {paused}"
    );
    let edges = paused["data"]["edges"]
        .as_array()
        .unwrap_or_else(|| panic!("pause lists the edges play ran: {paused}"));
    let changes = paused["data"]["changes"].as_array().unwrap();
    let t = ps(&paused["t_ms"]);
    assert!(
        edges.iter().any(|change| {
            change["refs"][0] == "nano.D2" && change["level"] == "high" && ps(&change["at_ms"]) <= t
        }),
        "pause lists the press from this play, through t={t}: {paused}"
    );
    assert!(
        changes.iter().chain(edges).all(|change| {
            let at = &change["at_ms"];
            let at = if at.is_null() { &change["by_ms"] } else { at };
            ps(at) <= t
        }),
        "every listed change happened during the play, through t={t}: {paused}"
    );
    // Slow motion is what a tick costs when the engine takes longer than the slice it
    // simulates, so the floor is only that time moved after the first frame. The ceiling is
    // the measured interval plus one tick. The loop applies a due tick before it reads
    // `pause`, and that tick can have started before this clock. A second tick of slack
    // would let a session playing at twice wall speed pass.
    let margin = orbe_session::viewer::TICK;
    let allowed_ps = u64::try_from(elapsed.saturating_add(margin).as_nanos())
        .unwrap()
        .saturating_mul(1000);
    assert!(
        t > ticked && t <= allowed_ps,
        "play advanced from {ticked} to {t} ps during {elapsed:?}; the margin is one tick"
    );

    while !seen
        .iter()
        .any(|m: &Value| m["type"] == "frame" && m["state"] == "paused")
    {
        viewer.until("frame", &mut seen);
    }
    let playing: Vec<&Value> = seen
        .iter()
        .filter(|m| m["state"] == "playing" && m["t_ps"] != 0)
        .collect();
    assert!(!playing.is_empty(), "frames from play's ticks");
    assert!(
        playing.iter().all(|f| f.get("speed").is_none()),
        "{playing:?}"
    );
    assert!(playing.iter().all(|f| f["ratio"].as_f64().unwrap() > 0.0));

    let again = viewer.run(1, "play", None, &mut seen);
    assert_eq!(again["state"], "playing");
    let stepped = runtime
        .orbe(dir.path(), &["step", "1ms", "--json"])
        .ok()
        .json();
    assert_eq!(stepped["state"], "paused", "a step stops play");
    runtime.orbe(dir.path(), &["close"]).ok();
}

/// A session slower than real time has its next tick due when one ends. What queued during that
/// tick still all runs before the next, so a round of reads waits one tick and not one each.
#[test]
fn what_queued_during_a_slow_tick_all_runs_before_the_next() {
    let (runtime, dir, page) = (Runtime::new(), project("open\n"), page());
    let mut open = runtime.command(dir.path(), &["open"]);
    // A tick of 16 to 20 slices takes about 300 ms.
    let open = open.env("ORBE_TEST_SLICE_WALL", "15ms").output().unwrap();
    Run::new(open).ok();
    let url = url(&runtime, dir.path(), page.path());
    let mut viewer = Viewer::connect(&url);
    let mut seen = Vec::new();
    viewer.run(0, "play", None, &mut seen);
    while viewer.until("frame", &mut seen)["ratio"].is_null() {}

    for id in 1..=10 {
        viewer.send(json!({"id": id, "cmd": "get", "ref": "@led1"}));
    }
    seen.clear();
    while viewer.until("reply", &mut seen)["id"] != 10 {}
    let first = seen.iter().position(|m| m["type"] == "reply").unwrap();
    let ticks = seen[first..]
        .iter()
        .filter(|m| m["type"] == "frame")
        .count();
    // One, when a tick ends while the reads arrive.
    assert!(ticks <= 1, "{ticks} ticks between 10 reads");
    runtime.orbe(dir.path(), &["close"]).ok();
}

/// A tick far longer than its 16 ms lets a press in after 16 ms of wall time, and the button shows
/// before the tick ends. A page that joins, the CLI's commands and `pause` land in it too, and the
/// means and the list lose nothing.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the clock shows a command waited for a part of a tick, not for its end"
)]
fn a_press_is_answered_and_shown_in_the_middle_of_a_slow_tick() {
    let (runtime, dir, page) = (Runtime::new(), project("open\n"), page());
    let mut open = runtime.command(dir.path(), &["open"]);
    // A tick of 16 to 20 slices takes 2 s, and a part of one 100 ms.
    let open = open.env("ORBE_TEST_SLICE_WALL", "100ms").output().unwrap();
    Run::new(open).ok();
    let url = url(&runtime, dir.path(), page.path());
    let mut one = Viewer::connect(&url);
    let seen = &mut Vec::new();
    let button = one.until("scene", seen)["channels"]["switches"]
        .as_array()
        .unwrap()
        .iter()
        .position(|switch| switch == "@btn1")
        .unwrap();
    let down = |frame: &Value| frame["switches"][button] == 1;

    one.run(1, "play", None, seen);
    let first = loop {
        let frame = one.until("frame", seen);
        if !frame["ratio"].is_null() {
            break frame["t_ps"].as_u64().unwrap();
        }
    };
    let sent = Instant::now();
    let pressed = one.run(2, "press", Some("@btn1"), seen);
    assert_eq!(pressed["ok"], true, "{pressed}");
    let shown = loop {
        let frame = one.until("frame", seen);
        if down(&frame) {
            break frame;
        }
    };
    let waited = sent.elapsed();
    assert!(waited < Duration::from_millis(1000), "{waited:?}");
    assert!(shown["ratio"].is_null(), "the tick has not ended: {shown}");
    let read = runtime.orbe(dir.path(), &["get", "@btn1", "--json"]).ok();
    let read_at = ps(&read.json()["t_ms"]);
    assert!(read_at < first + 16_000_000_000, "{read_at}");

    // It joins once the tick has ended, so the first page's means are those of whole ticks.
    let mut two = Viewer::connect(&url);
    let joined = two.until("frame", &mut Vec::new());
    assert!(joined["t_ps"].as_u64().unwrap() >= first + 16_000_000_000);
    assert!(down(&joined));
    while one.until("frame", seen)["t_ps"] != joined["t_ps"] {}

    let sent = Instant::now();
    let paused = runtime
        .orbe(dir.path(), &["pause", "--json", "--edges"])
        .ok()
        .json();
    let waited = sent.elapsed();
    assert!(waited < Duration::from_millis(1000), "{waited:?}");
    let t_ps = ps(&paused["t_ms"]);
    let into = t_ps - joined["t_ps"].as_u64().unwrap();
    assert!(into < 16_000_000_000, "{into}");
    assert_eq!(ps(&paused["data"]["from_ms"]), 0);
    let edges = paused["data"]["edges"].as_array().unwrap();
    // The contact bounces, so the press is the first edge.
    assert_eq!(edges[0]["refs"][0], "nano.D2", "{paused}");
    let pressed_at = ps(&pressed["t_ms"]);
    let landed = ps(&edges[0]["at_ms"]);
    assert!(
        (pressed_at..read_at).contains(&landed),
        "{pressed_at} {paused}"
    );
    runtime.orbe(dir.path(), &["close"]).ok();
}

/// Presses `@btn1` for 500 ms, then steps 50 ms past its release, and returns `get @led1`.
fn pulse(runtime: &Runtime, dir: &Path) -> Value {
    for args in [
        &["press", "@btn1"][..],
        &["step", "500ms"],
        &["release", "@btn1"],
        &["step", "50ms"],
    ] {
        runtime.orbe(dir, args).ok();
    }
    runtime.orbe(dir, &["get", "@led1", "--json"]).ok().json()
}

fn assert_drawn_as_read(frame: &Value, got: &Value) {
    assert_eq!(frame["state"], "paused");
    assert_eq!(frame["t_ps"].as_u64(), Some(ps(&got["t_ms"])));
    // `get` gives 0 under 1 nA, and the page draws the solved value.
    let drawn = frame["led_a"][0].as_f64().unwrap();
    let read = got["data"]["value"]["i"].as_f64().unwrap();
    assert!(
        if read == 0.0 {
            drawn.abs() < 1e-9
        } else {
            (drawn / read - 1.0).abs() < 1e-3
        },
        "the page draws @led1 at the current `get` reads: {frame} {got}"
    );
}

#[test]
fn a_page_that_joins_late_draws_each_led_as_get_reads_it() {
    let runtime = Runtime::new();
    let (dir, _page, url) = opened(&runtime);
    let first = Viewer::connect(&url);
    first.leave();

    let got = pulse(&runtime, dir.path());
    assert_eq!(got["data"]["value"]["state"], "off");
    let mut late = Viewer::connect(&url);
    assert_drawn_as_read(&late.until("frame", &mut Vec::new()), &got);

    let got = pulse(&runtime, dir.path());
    let mut seen = Vec::new();
    while late.until("frame", &mut seen)["t_ps"].as_u64() != Some(ps(&got["t_ms"])) {}
    let mut second = Viewer::connect(&url);
    assert_drawn_as_read(&second.until("frame", &mut Vec::new()), &got);
    runtime.orbe(dir.path(), &["close"]).ok();
}

#[test]
fn a_viewer_leaving_keeps_the_session_and_close_ends_the_rest() {
    let runtime = Runtime::new();
    let (dir, _page, url) = opened(&runtime);
    let first = Viewer::connect(&url);
    let mut second = Viewer::connect(&url);
    let mut seen = Vec::new();
    second.until("frame", &mut seen);
    assert_eq!(seen[0]["reopen"], "orbe open --headed");
    drop(first);
    runtime.orbe(dir.path(), &["step", "10ms"]).ok();
    let pid = runtime.daemon();

    runtime.orbe(dir.path(), &["close"]).ok();
    let mut seen = Vec::new();
    while let Some(message) = second.next() {
        seen.push(message);
    }
    assert_eq!(
        seen.last(),
        Some(&json!({"type": "closed", "reason": "It was closed with `orbe close`."}))
    );
    wait_until("the session process ends", || gone(pid));
}

/// The wait after the last page starts again at each command, however long that one runs.
#[test]
fn a_session_plays_on_while_a_page_is_open_and_ends_a_while_after_the_last_one() {
    let (runtime, dir, page) = (Runtime::new(), project("open\n"), page());
    let mut open = runtime.command(dir.path(), &["open"]);
    let open = open
        .env("ORBE_TEST_IDLE_TIMEOUT", "1s")
        .env("ORBE_TEST_LEFT_TIMEOUT", "1s")
        .env("ORBE_TEST_SLICE_WALL", "15ms");
    Run::new(open.output().unwrap()).ok();
    let url = url(&runtime, dir.path(), page.path());
    let past_the_wait = || std::thread::sleep(Duration::from_millis(1500));
    let (killed, reloaded) = (Viewer::connect(&url), Viewer::connect(&url));
    runtime.orbe(dir.path(), &["play"]).ok();
    drop(killed);
    past_the_wait();
    reloaded.leave();
    let last = Viewer::connect(&url);
    past_the_wait();
    drop(last);
    let step = runtime.orbe(dir.path(), &["step", "150ms"]).ok();
    // Over 1.5 s, past the wait.
    assert!(step.stderr.starts_with("ran at 0.0"), "{}", step.stderr);
    runtime.orbe(dir.path(), &["play"]).ok();
    wait_until("the session ends", || runtime.daemons().is_empty());
}

#[test]
fn a_viewer_that_dies_lets_go_of_what_only_it_held() {
    let runtime = Runtime::new();
    let (dir, _page, url) = opened(&runtime);
    // Longer than a page's press holds its button.
    let lit = || {
        runtime.orbe(dir.path(), &["step", "100ms"]).ok();
        let got = runtime.orbe(dir.path(), &["get", "@led1", "--json"]).ok();
        got.json()["data"]["value"]["state"] == "lit"
    };
    let press = |id: u64| {
        let mut viewer = Viewer::connect(&url);
        let reply = viewer.run(id, "press", Some("@btn1"), &mut Vec::new());
        (viewer, reply["ok"] == true)
    };
    // A dropped socket ends with no WebSocket close, as a killed browser's does.
    let dies = |viewer: Viewer, left: u64| {
        drop(viewer);
        wait_until("the session sees the viewer go", || {
            let got = runtime.orbe(dir.path(), &["get", "--json"]);
            got.ok().json()["data"]["viewers"] == left
        });
    };

    runtime.orbe(dir.path(), &["step", "100ms"]).ok();
    let (alone, pressed) = press(1);
    assert!(pressed && lit());
    dies(alone, 0);
    assert!(!lit(), "nobody holds the button");

    let (first, pressed) = press(2);
    let (second, again) = press(3);
    assert!(pressed && !again);
    dies(first, 1);
    assert!(lit(), "the other page still holds it");
    dies(second, 0);
    assert!(!lit(), "nobody holds the button");

    runtime.orbe(dir.path(), &["press", "@btn1"]).ok();
    let (page, pressed) = press(4);
    assert!(!pressed);
    dies(page, 0);
    assert!(lit(), "the CLI still holds it");
    runtime.orbe(dir.path(), &["close"]).ok();
}

/// One press and one drag are one entry each in the project's log, from where it started to where
/// the page let go, whichever page it came from and however long the hand rests. A value typed
/// is one of its own.
#[test]
fn the_log_keeps_each_gesture_on_a_page_once() {
    let runtime = Runtime::new();
    let dir = project("open\n");
    let joystick = dir.path().join("parts/joystick-ky023");
    live::common::install_part("joystick-ky023", &joystick);
    let joy = "\"parts\": { \"joy\": { \"type\": \"joystick-ky023\" },";
    live::edit_scene(&dir, "\"parts\": {", joy);
    runtime.orbe(dir.path(), &["log", "on"]).ok();
    runtime.orbe(dir.path(), &["open"]).ok();
    let page = page();
    let url = url(&runtime, dir.path(), page.path());
    let (mut one, mut two) = (Viewer::connect(&url), Viewer::connect(&url));
    let seen = &mut Vec::new();
    one.run(1, "press", Some("@btn1"), seen);
    two.run(1, "snapshot", None, seen);
    runtime.orbe(dir.path(), &["step", "100ms"]).ok();
    one.run(2, "release", Some("@btn1"), seen);
    let mut id = 1;
    let mut sends = |mut message: Value| {
        id += 1;
        message["id"] = json!(id);
        two.send(message);
        two.until("reply", seen)["reply"]["ok"] == true
    };
    let drag = |axis: &str, value: f64| {
        let param = format!("@joy.{axis}.position");
        json!({"cmd": "set", "ref": param, "value": value, "rest": 0.5, "drag": 0.5})
    };
    let back = json!({"cmd": "set", "ref": "@joy.x.position", "value": 0.5, "drag": 0.5});
    let let_go = json!({"cmd": "let_go"});
    assert!(sends(drag("x", 0.4)) && sends(drag("y", 0.2)));
    std::thread::sleep(Duration::from_millis(1100));
    assert!(sends(drag("x", 0.9)) && sends(back.clone()) && sends(let_go.clone()));
    assert!(sends(drag("x", 0.7)) && sends(let_go));
    for (value, ok) in [(0.1, true), (7.0, false), (0.3, true)] {
        let set = json!({"cmd": "set", "ref": "@joy.x.position", "value": value});
        assert_eq!(sends(set), ok);
    }
    two.run(20, "play", None, seen);
    two.run(21, "pause", None, seen);
    // One that a page leaves behind ends with the page.
    one.run(3, "press", Some("@btn1"), seen);
    one.leave();

    let entries = || {
        let log = runtime.orbe(dir.path(), &["log", "--json"]).ok().json();
        let entries = log["data"]["entries"].as_array().unwrap().clone();
        let page = entries.iter().filter(|entry| entry["kind"] == "page");
        page.map(|entry| format!("{} {}", entry["ended"], entry["did"]).replace('"', ""))
            .collect::<Vec<_>>()
    };
    wait_until("the page's press ends", || entries().len() == 9);
    let want = [
        "ok page: pressed @btn1, t=0s to 0.1s",
        "ok page: moved @joy.x.position from 0.5 to 0.9 and back, moved @joy.y.position from 0.5 to 0.2, t=0.1s",
        "ok page: moved @joy.x.position from 0.5 to 0.7, t=0.1s",
        "ok page: set @joy.x.position to 0.1, t=0.1s",
        "refused page: set @joy.x.position to 7.0, ",
        "ok page: set @joy.x.position to 0.3, ",
        "ok page: pressed play, ",
        "ok page: pressed pause, ",
        "ok page: pressed @btn1, ",
    ];
    for (did, start) in entries().iter().zip(want) {
        assert!(did.starts_with(start), "{did}");
    }

    // Deleted while a hand is on the page, the log stays so.
    two.run(23, "press", Some("@btn1"), seen);
    let log = dir.path().join(".orbe/log");
    std::fs::remove_dir_all(&log).unwrap();
    two.run(24, "release", Some("@btn1"), seen);
    two.run(25, "press", Some("@btn1"), seen);
    runtime.orbe(dir.path(), &["close"]).ok();
    assert!(!log.exists());
}

/// An `xdg-open` that records the URL it was given.
fn xdg_open(dir: &Path) -> (PathBuf, PathBuf) {
    let bin = dir.join("bin");
    fs::create_dir(&bin).unwrap();
    let log = dir.join("xdg.log");
    let script = bin.join("xdg-open");
    fs::write(
        &script,
        "#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"$ORBE_XDG_LOG\"\n",
    )
    .unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    (bin, log)
}

#[test]
fn open_headed_opens_a_browser_only_when_no_viewer_is_connected() {
    let runtime = Runtime::new();
    let dir = project("open\n");
    let page = page();
    let tools = tempfile::tempdir().unwrap();
    let (bin, log) = xdg_open(tools.path());
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let headed = |args: &[&str]| {
        let output = runtime
            .command(dir.path(), args)
            .env("ORBE_VIEWER_DIR", page.path())
            .env("PATH", &path)
            .env("ORBE_XDG_LOG", &log)
            .output()
            .unwrap();
        Run::new(output)
    };

    let first = headed(&["open", "--headed"]);
    assert_eq!(first.code, 0, "{}{}", first.stdout, first.stderr);
    let url = first.stdout.lines().next_back().unwrap().to_string();
    assert!(url.starts_with("http://127.0.0.1:"), "{}", first.stdout);
    wait_until("xdg-open ran", || {
        fs::read_to_string(&log).is_ok_and(|text| text.trim() == url)
    });
    let opened = fs::read_to_string(&log).unwrap();

    let mut viewer = Viewer::connect(&url);
    viewer.until("scene", &mut Vec::new());
    let second = headed(&["open", "--headed"]);
    assert_eq!(second.code, 0, "{}{}", second.stdout, second.stderr);
    assert!(
        second.stdout.lines().any(|line| line == url),
        "{}",
        second.stdout
    );
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        opened,
        "a connected viewer opens no browser"
    );

    for args in [&["open"][..], &["get"]] {
        let named = headed(args).ok();
        assert!(
            named.stdout.ends_with(&format!("\n{url}\n")),
            "{}",
            named.stdout
        );
    }
    assert_eq!(fs::read_to_string(&log).unwrap(), opened);
    viewer.leave();
    runtime.orbe(dir.path(), &["close"]).ok();
}

/// A project a page is open on. Its test reads all there is, the board's own two lights too.
struct Watched {
    runtime: Runtime,
    dir: TempDir,
    _page: TempDir,
    viewer: Viewer,
    /// The last word it got.
    last: Value,
}

const READS_ALL: &str =
    "open\nstep 150ms\nexpect @led1 off\nexpect @nano.led_pwr lit\nexpect @nano.led_l.i < 1A\n";

impl Watched {
    fn new() -> Watched {
        let (runtime, dir, page) = (Runtime::new(), project(READS_ALL), page());
        // The part files are links to ones every test shares, and each link a test makes moves
        // their change time, as an edit during a run does. `orbe add` writes files of its own.
        let (parts, linked) = (dir.path().join("parts"), dir.path().join(".linked"));
        fs::rename(&parts, &linked).unwrap();
        live::common::copy_dir(&linked, &parts);
        fs::write(dir.path().join("orbe.jsonc"), "{ \"format\": 1 }\n").unwrap();
        runtime.orbe(dir.path(), &["open"]).ok();
        let url = url(&runtime, dir.path(), page.path());
        let viewer = Viewer::connect(&url);
        let mut watched = Watched {
            runtime,
            dir,
            _page: page,
            viewer,
            last: Value::Null,
        };
        watched.write("button/button.ino", "void setup() {}\n");
        watched.build();
        watched.says("not tested yet");
        watched
    }

    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn write(&self, name: &str, text: &str) {
        fs::create_dir_all(self.at(name).parent().unwrap()).unwrap();
        fs::write(self.at(name), text).unwrap();
    }

    /// Writes the program again, as the quickest build that gives the same one does.
    fn build(&self) {
        let hex = self.at("build/button.ino.hex");
        fs::write(&hex, fs::read(&hex).unwrap()).unwrap();
        let file = fs::File::options().write(true).open(&hex).unwrap();
        let own = file.metadata().unwrap().modified().unwrap();
        file.set_modified(own + Duration::from_millis(250)).unwrap();
        // The clock of a disk moves in steps.
        std::thread::sleep(Duration::from_millis(20));
    }

    /// Runs `orbe test` and gives the message the page gets when it ends.
    fn test(&mut self, args: &[&str], label: &str) -> Value {
        self.runtime
            .orbe(self.dir.path(), &[&["test"], args].concat());
        // Longer than the wait between two looks.
        self.comes_to(label, 15)
    }

    /// Starts `orbe test` and comes back once it runs.
    fn start(&self) -> std::process::Child {
        let mut command = self.runtime.command(self.dir.path(), &["test"]);
        let mut run = command.stdout(Stdio::null()).spawn().unwrap();
        while !self.at(".orbe/testing").exists() {
            assert!(run.try_wait().unwrap().is_none(), "the run left no mark");
        }
        run
    }

    fn says(&mut self, label: &str) -> Value {
        self.comes_to(label, 0)
    }

    /// The page's message once its word or its reason is `label` and it got no other for `quiet`
    /// reads.
    fn comes_to(&mut self, label: &str, quiet: usize) -> Value {
        let mut since = 0;
        // A read ends after 50 ms, with a message or without.
        for _ in 0..200 {
            if let Ok(Message::Text(text)) = self.viewer.socket.read() {
                let message: Value = serde_json::from_str(&text).unwrap();
                if message["type"] == "tested" {
                    (self.last, since) = (message, 0);
                }
            } else {
                since += 1;
            }
            if (self.last["label"] == label || self.last["why"] == label) && since >= quiet {
                return self.last.clone();
            }
        }
        panic!("the page never said {label}, last {}", self.last);
    }
}

const CHANGED: &str = "changed since the test";

/// Any one file the result rests on, changed, added or gone, ends it, and the same bytes
/// back bring it back.
#[test]
fn a_page_says_tested_only_while_the_project_is_as_it_was() {
    let mut page = Watched::new();
    page.write("libraries/Debounce/Debounce.h", "int a;\n");
    page.build();
    let tested = page.test(&[], "1 test passed");
    assert_eq!(tested["state"], "tested");
    let files = json!([{ "file": "tests/a.test", "outcome": "passed" }]);
    assert_eq!(tested["tests"], files);
    for file in [
        "scene.jsonc",
        "build/button.ino.hex",
        "button/button.ino",
        "libraries/Debounce/Debounce.h",
        "tests/a.test",
    ] {
        let before = fs::read_to_string(page.at(file)).unwrap();
        page.write(file, &before.replacen('\n', "\n\n", 1));
        assert_eq!(page.says(CHANGED)["state"], "unsure", "{file}");
        page.write(file, &before);
        assert_eq!(page.says("1 test passed")["tests"], files, "{file}");
    }
    page.write("tests/b.test", "open\n");
    page.says(CHANGED);
    fs::remove_file(page.at("tests/b.test")).unwrap();
    page.says("1 test passed");
    fs::remove_file(page.at("orbe.jsonc")).unwrap();
    page.says("");
}

/// A run that failed, left a test out, was stopped or saw an edit never reads as tested.
#[test]
fn a_page_says_tested_only_after_a_whole_run_that_passed() {
    let mut page = Watched::new();
    page.write(
        "tests/b.test",
        "# Lights it,\n# at once.\nopen\nexpect @led1 lit\n",
    );
    let failed = page.test(&[], "1 of 2 tests failed");
    assert_eq!(failed["state"], "failed");
    let first = &failed["tests"][0];
    assert_eq!(first["about"], "Lights it, at once.");
    let why = first["why"].as_str().unwrap();
    assert!(
        why.starts_with("Line 4: `expect @led1 lit`. At 0s: led1 off"),
        "{why}"
    );
    // One that opens no scene fails beside the others, and alone it leaves no result.
    page.write("tests/b.test", "press @btn1\n");
    page.test(&[], "1 of 2 tests failed");
    page.test(&["tests/b.test"], "test not finished");
    page.test(&["tests/a.test"], "1 of 2 tests run");
    fs::remove_file(page.at("tests/b.test")).unwrap();
    page.test(&[], "1 test passed");

    let mut run = page.start();
    run.kill().unwrap();
    run.wait().unwrap();
    page.says("test not finished");
    let (mut first, mut second) = (page.start(), page.start());
    assert!(first.wait().unwrap().success() && second.wait().unwrap().success());
    page.says("1 test passed");
    for (file, text) in [
        ("button/button.ino", "int a;\n"),
        ("tests/a.test", READS_ALL),
    ] {
        let mut run = page.start();
        page.write(file, text);
        run.wait().unwrap();
        page.says(CHANGED);
    }
}

/// A sketch edited and not built never reads as tested, whatever its dates say.
#[test]
fn a_page_says_when_the_sketch_was_not_built() {
    let mut page = Watched::new();
    page.build();
    page.write("button/pins.h", "int a;\n");
    // No test ran yet, as after `git clone`, so only the dates tell.
    let close = page.test(&[], "1 test passed, with notes");
    assert!(
        close["next"]
            .as_str()
            .unwrap()
            .starts_with("Build the sketch")
    );
    page.build();
    page.test(&[], "1 test passed");
    // The program is the one of the last run, and its sketch is not.
    fs::remove_file(page.at("button/pins.h")).unwrap();
    let older = page.test(
        &[],
        "The sketch is newer than its program, so the last test ran an older sketch.",
    );
    assert_eq!(older["label"], CHANGED);
    // Put back, it is the sketch the program is known to come from.
    page.write("button/pins.h", "int a;\n");
    page.test(&[], "1 test passed");
    page.write("button/pins.h", "int b;\n");
    page.build();
    page.test(&[], "1 test passed");
    let shared = page.dir.path().with_extension("h");
    fs::write(&shared, "int a;\n").unwrap();
    let include = format!("#include \"{}\"\n", shared.display());
    page.write("button/button.ino", &include);
    page.build();
    page.test(&[], "1 test passed, with notes");
    fs::remove_file(shared).unwrap();
}
