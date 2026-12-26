//! `orbe add` against a registry built from this commit. Nothing here calls orbefab.com.

#[path = "registry_env.rs"]
mod registry_env;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::net::TcpListener;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

struct Close<'a>(&'a Path);

impl Drop for Close<'_> {
    fn drop(&mut self) {
        let _ = Command::new(env!("CARGO_BIN_EXE_orbe"))
            .arg("close")
            .current_dir(self.0)
            .output();
    }
}

fn run(dir: &Path, args: &[&str], registry: &str) -> (i32, String, String) {
    run_env(dir, args, registry, &[])
}

fn run_env(
    dir: &Path,
    args: &[&str],
    registry: &str,
    env: &[(&str, &str)],
) -> (i32, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_orbe"));
    command
        .args(args)
        .current_dir(dir)
        .env("ORBE_REGISTRY", registry);
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.output().unwrap();
    (
        output.status.code().unwrap_or(1),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn file_template(dir: &Path) -> String {
    format!("file://{}/{{name}}.json", dir.display())
}

/// A copy of the built index, with `led-5mm`'s row changed, and that part's record beside it.
fn led_index(edit: impl Fn(&mut Value)) -> (tempfile::TempDir, String) {
    let src = registry_env::dir();
    let dir = tempfile::tempdir().unwrap();
    let index: Value = serde_json::from_slice(&fs::read(src.join("index.json")).unwrap()).unwrap();
    let row = index["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "led-5mm")
        .expect("led-5mm");
    let url = row["url"].as_str().unwrap().to_string();
    fs::copy(src.join(&url), dir.path().join(&url)).unwrap();
    let mut index = index;
    let row = index["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["name"] == "led-5mm")
        .unwrap();
    edit(row);
    fs::write(
        dir.path().join("index.json"),
        serde_json::to_vec_pretty(&index).unwrap(),
    )
    .unwrap();
    let record = format!("file://{}/{url}", dir.path().display());
    (dir, record)
}

struct Server {
    port: u16,
    cert: PathBuf,
    count: PathBuf,
    child: Child,
    _dir: tempfile::TempDir,
}

impl Server {
    fn bind(root: PathBuf, mode: Mode) -> Server {
        let dir = tempfile::tempdir().unwrap();
        let cert = dir.path().join("cert.pem");
        let key = dir.path().join("key.pem");
        let made = Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-keyout",
                key.to_str().unwrap(),
                "-out",
                cert.to_str().unwrap(),
                "-days",
                "1",
                "-nodes",
                "-subj",
                "/CN=127.0.0.1",
                "-addext",
                "subjectAltName=IP:127.0.0.1",
                "-addext",
                "basicConstraints=CA:TRUE",
            ])
            .output()
            .unwrap();
        assert!(
            made.status.success(),
            "openssl: {}",
            String::from_utf8_lossy(&made.stderr)
        );
        let script = dir.path().join("serve.py");
        fs::write(&script, SERVE_PY).unwrap();
        let port_file = dir.path().join("port");
        let count = dir.path().join("redirects");
        let log = File::create(dir.path().join("log")).unwrap();
        let mode_arg = match mode {
            Mode::Status(code) => code.to_string(),
            Mode::RedirectAt => "redirect".to_string(),
            Mode::Observe => "observe".to_string(),
            Mode::AfterFirst(answer) => format!("after-first:{answer}"),
            Mode::QuietOnce(path) => format!("quiet-once:{path}"),
            Mode::QuietAfter(answers) => format!("quiet-after:{answers}"),
            Mode::Gzip => "gzip".to_string(),
        };
        let child = Command::new("python3")
            .arg(&script)
            .arg(&port_file)
            .arg(&cert)
            .arg(&key)
            .arg(&root)
            .arg(&mode_arg)
            .arg(&count)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let mut server = Server {
            port: 0,
            cert,
            count,
            child,
            _dir: dir,
        };
        server.port = wait_port(&port_file, server._dir.path().join("log"));
        server
    }

    fn template(&self) -> String {
        format!("https://127.0.0.1:{}/{{name}}.json", self.port)
    }

    fn trust(&self) -> Vec<(&str, String)> {
        let cert = self.cert.display().to_string();
        vec![("SSL_CERT_FILE", cert.clone()), ("CURL_CA_BUNDLE", cert)]
    }

    fn redirect_count(&self) -> usize {
        fs::read_to_string(&self.count)
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.is_empty())
            .count()
    }

    fn paths(&self) -> Vec<String> {
        fs::read_to_string(&self.count)
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// How many connections have asked for something.
    fn connections(&self) -> usize {
        fs::read_to_string(self.count.with_extension("connections"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn clear_paths(&self) {
        fs::write(&self.count, "").unwrap();
    }

    fn max_inflight(&self) -> usize {
        fs::read_to_string(self.count.with_extension("max"))
            .unwrap_or_default()
            .trim()
            .parse()
            .unwrap_or(0)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait_port(port_file: &Path, log: PathBuf) -> u16 {
    for _ in 0..100 {
        if let Ok(text) = fs::read_to_string(port_file)
            && let Ok(port) = text.trim().parse()
        {
            return port;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!(
        "https server wrote no port: {}",
        fs::read_to_string(log).unwrap_or_default()
    );
}

enum Mode {
    /// Every request is this status, with an empty body.
    Status(u16),
    /// A request whose path still contains `@` is a 307 to the same path with `@` written
    /// `%40`. A request that is already percent-encoded is the file.
    RedirectAt,
    /// Serve the registry. Each path is logged, and overlapping requests are counted.
    Observe,
    /// As `Observe`, for a connection's first request only. Each later one gets this status
    /// code, or `stale`, a 200 with other bytes.
    AfterFirst(&'static str),
    /// As `Observe`, but the first request for the path that ends in this gets no answer.
    QuietOnce(String),
    /// As `Observe` for this many requests. Each later one gets no answer.
    QuietAfter(usize),
    /// Serve the registry gzipped to a request that asks for gzip. Each path is logged with the
    /// request's `Accept-Encoding`.
    Gzip,
}

const SERVE_PY: &str = r#"
import gzip
import os
import socketserver
import ssl
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import unquote

port_file, cert, key, root, mode, count_file = sys.argv[1:7]
seen = set()
lock = threading.Lock()
inflight = 0
max_inflight = 0
# The gate for the wave currently held open. `entered` counts requests that
# have joined it. A finished wave (entered == width) is replaced by the next.
gate = None

class Gate:
    def __init__(self, width):
        self.width = width
        self.entered = 0
        self.barrier = threading.Barrier(width)

class ThreadingServer(socketserver.ThreadingMixIn, HTTPServer):
    daemon_threads = True

class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if mode.split(":")[0] in ("observe", "after-first", "quiet-once", "quiet-after"):
            self.observe(path)
            return
        if mode == "gzip":
            self.gzipped(path)
            return
        if mode != "redirect":
            self.send_response(int(mode))
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        decoded = unquote(path)
        if "@" in path and "%40" not in path and decoded not in seen:
            seen.add(decoded)
            location = decoded.lstrip("/").replace("@", "%40")
            with open(count_file, "a", encoding="utf-8") as handle:
                handle.write("1\n")
            self.send_response(307)
            self.send_header("Location", location)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        rel = decoded.lstrip("/")
        if not rel or any(part == ".." for part in rel.split("/")):
            body = b"no"
            self.send_response(404)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        try:
            with open(os.path.join(root, rel), "rb") as handle:
                body = handle.read()
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except OSError:
            body = b"no"
            self.send_response(404)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    def observe(self, path):
        global inflight, max_inflight, gate
        first = not getattr(self, "asked", False)
        self.asked = True
        width = 1
        raw = self.headers.get("X-Orbe-Parallel")
        if raw:
            try:
                width = int(raw.strip())
            except ValueError:
                width = 1
        if width < 1:
            width = 1
        with lock:
            inflight += 1
            if inflight > max_inflight:
                max_inflight = inflight
            with open(count_file, "a", encoding="utf-8") as handle:
                handle.write(path + "\n")
            if first:
                with open(count_file + ".connections", "a", encoding="utf-8") as handle:
                    handle.write("1\n")
            with open(count_file + ".max", "w", encoding="utf-8") as handle:
                handle.write(str(max_inflight) + "\n")
            kind, _, arg = mode.partition(":")
            quiet = kind == "quiet-once" and path.endswith(arg) and path not in seen
            if quiet:
                seen.add(path)
            if kind == "quiet-after":
                seen.add(len(seen))
                quiet = len(seen) > int(arg)
            if width > 1 and first:
                if gate is None or gate.entered >= gate.width:
                    gate = Gate(width)
                burst = gate
                burst.entered += 1
            else:
                burst = None
        try:
            if burst is not None:
                burst.barrier.wait()
            if quiet:
                time.sleep(600)
            elif kind == "after-first" and not first:
                body = b"stale"
                self.send_response(200 if arg == "stale" else int(arg))
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            else:
                self.serve_file(path)
        finally:
            with lock:
                inflight -= 1

    def gzipped(self, path):
        accept = self.headers.get("Accept-Encoding", "")
        with open(count_file, "a", encoding="utf-8") as handle:
            handle.write(path + " " + accept + "\n")
        rel = unquote(path).lstrip("/")
        try:
            with open(os.path.join(root, rel), "rb") as handle:
                body = handle.read()
        except OSError:
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        self.send_response(200)
        if "gzip" in accept:
            body = gzip.compress(body, mtime=0)
            self.send_header("Content-Encoding", "gzip")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def serve_file(self, path):
        decoded = unquote(path)
        rel = decoded.lstrip("/")
        if not rel or any(part == ".." for part in rel.split("/")):
            body = b"no"
            code = 404
        else:
            try:
                with open(os.path.join(root, rel), "rb") as handle:
                    body = handle.read()
                code = 200
            except OSError:
                body = b"no"
                code = 404
        self.send_response(code)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt, *args):
        return

context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(cert, key)
server = ThreadingServer(("127.0.0.1", 0), Handler)
server.socket = context.wrap_socket(server.socket, server_side=True)
with open(port_file, "w", encoding="utf-8") as handle:
    handle.write(str(server.server_address[1]))
server.serve_forever()
"#;

#[test]
fn a_part_install_follows_an_at_redirect_and_writes_the_copy() {
    let server = Server::bind(registry_env::dir().to_path_buf(), Mode::RedirectAt);
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let cache_home = cache.path().display().to_string();
    let trust = server.trust();
    let mut env: Vec<(&str, &str)> = trust
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    env.push(("XDG_CACHE_HOME", cache_home.as_str()));
    let (code, stdout, stderr) = run_env(dir.path(), &["add", "led-5mm"], &server.template(), &env);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert_eq!(stdout, "wrote parts/led-5mm 0.3.4\nwrote orbe.jsonc\n");
    assert!(dir.path().join("parts/led-5mm/part.jsonc").is_file());
    assert_eq!(
        server.redirect_count(),
        0,
        "the client asks for the percent-encoded record"
    );
}

#[test]
fn a_board_nests_its_chip_and_can_be_added_again_beside_that_chip() {
    let registry = registry_env::template();
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run(dir.path(), &["add", "atmega328p-tqfp32"], &registry);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(
        dir.path()
            .join("parts/atmega328p-tqfp32/part.jsonc")
            .is_file()
    );
    let (code, stdout, stderr) = run(dir.path(), &["add", "nano-board"], &registry);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.contains("wrote parts/nano-board "), "{stdout}");
    assert!(
        dir.path()
            .join("parts/nano-board/parts/atmega328p-tqfp32/part.jsonc")
            .is_file()
    );
    fs::remove_dir_all(dir.path().join("parts/nano-board")).unwrap();
    let (code, stdout, stderr) = run(dir.path(), &["add", "nano-board"], &registry);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(
        dir.path()
            .join("parts/nano-board/parts/atmega328p-tqfp32/part.jsonc")
            .is_file()
    );
    assert!(
        dir.path()
            .join("parts/atmega328p-tqfp32/part.jsonc")
            .is_file()
    );
}

#[test]
fn an_interrupted_block_names_the_block_and_the_folders_to_remove() {
    let dir = tempfile::tempdir().unwrap();
    for id in [
        "breadboard-400",
        "led-5mm",
        "nano-board",
        "resistor-axial",
        "tactile-switch-6mm",
    ] {
        fs::create_dir_all(dir.path().join("parts").join(id)).unwrap();
    }
    let (code, stdout, stderr) = run(
        dir.path(),
        &["add", "nano-button-led"],
        &registry_env::template(),
    );
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.starts_with("error[part_exists]:"), "{stderr}");
    for id in [
        "led-5mm",
        "nano-board",
        "resistor-axial",
        "tactile-switch-6mm",
    ] {
        assert!(
            stderr.contains(&format!("parts/{id} is already there\n")),
            "{stderr}"
        );
    }
    assert!(
        stderr.contains("hint: remove them and run `orbe add nano-button-led`\n"),
        "{stderr}"
    );
    assert!(!stderr.contains("orbe add led-5mm"), "{stderr}");
    assert!(!dir.path().join("scene.jsonc").exists());
}

#[test]
fn a_part_this_orbe_reads_is_installed() {
    let registry = registry_env::template();
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run(dir.path(), &["add", "trimmer-3362p"], &registry);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let text = fs::read_to_string(dir.path().join("parts/trimmer-3362p/part.jsonc")).unwrap();
    assert!(text.contains("\"format\": 4"), "{text}");
}

#[test]
fn orbe_part_on_a_part_for_a_newer_orbe_says_it_needs_one() {
    let (major, rest) = env!("CARGO_PKG_VERSION").split_once('.').unwrap();
    let (minor, patch) = rest.split_once('.').unwrap();
    let newer = format!("{major}.{minor}.{}", patch.parse::<u64>().unwrap() + 1);
    let (dir, _) = led_index(|row| {
        row["orbe"] = json!(newer);
    });
    let project = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run(
        project.path(),
        &["part", "led-5mm"],
        &file_template(dir.path()),
    );
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.starts_with("error[part_format]:"), "{stderr}");
    assert!(
        stderr.contains("`led-5mm`") && stderr.contains("needs a newer orbe\n"),
        "{stderr}"
    );
    assert!(!stderr.contains("nothing was written"), "{stderr}");
    assert!(
        stderr.contains("hint: curl -fsSL https://orbefab.com/orbe/install.sh | sh\n"),
        "{stderr}"
    );
}

/// An orbe version newer than this one.
fn newer_orbe() -> String {
    let (major, rest) = env!("CARGO_PKG_VERSION").split_once('.').unwrap();
    let (minor, patch) = rest.split_once('.').unwrap();
    format!("{major}.{minor}.{}", patch.parse::<u64>().unwrap() + 1)
}

/// A copy of the built index in which each row `pick` takes names a newer orbe. Only the index
/// is copied, so a command that fetches a record fails.
fn index_for_newer(pick: impl Fn(&Value) -> bool) -> tempfile::TempDir {
    let src = registry_env::dir();
    let dir = tempfile::tempdir().unwrap();
    let mut index: Value =
        serde_json::from_slice(&fs::read(src.join("index.json")).unwrap()).unwrap();
    let newer = newer_orbe();
    for row in index["items"].as_array_mut().unwrap() {
        if pick(row) {
            row["orbe"] = json!(newer);
        }
    }
    fs::write(
        dir.path().join("index.json"),
        serde_json::to_vec_pretty(&index).unwrap(),
    )
    .unwrap();
    dir
}

const UPDATE_HINT: &str = "  hint: curl -fsSL https://orbefab.com/orbe/install.sh | sh\n";

/// A catalog only a newer orbe reads is not an empty one. Each listing says how many items need
/// a newer orbe and how to get it, and `orbe part` on a segment of such an id says the same.
#[test]
fn listings_of_a_catalog_only_a_newer_orbe_reads_say_to_update() {
    let dir = index_for_newer(|_| true);
    let registry = file_template(dir.path());
    let project = tempfile::tempdir().unwrap();
    let ok = |args: &[&str]| {
        let (code, stdout, stderr) = run(project.path(), args, &registry);
        assert_eq!(code, 0, "{args:?}: {stdout}{stderr}");
        assert!(stderr.is_empty(), "{args:?}: {stderr}");
        stdout
    };

    let text = ok(&["search"]);
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(
        text.contains(" parts and Blocks need a newer orbe\n"),
        "{text}"
    );
    assert!(text.ends_with(UPDATE_HINT), "{text}");
    assert!(!text.contains("blocks\n"), "{text}");

    let text = ok(&["search", "led"]);
    assert!(!text.contains("no part or Block that matches"), "{text}");
    assert!(
        text.contains(" parts and Blocks that match need a newer orbe\n"),
        "{text}"
    );
    assert!(text.ends_with(UPDATE_HINT), "{text}");

    let text = ok(&["blocks"]);
    assert!(text.contains(" Blocks need a newer orbe\n"), "{text}");
    assert!(text.ends_with(UPDATE_HINT), "{text}");

    for args in [
        &["search", "--json"][..],
        &["search", "--json", "led"],
        &["blocks", "--json"],
    ] {
        let json: Value = serde_json::from_str(&ok(args)).unwrap();
        let newer = &json["data"]["needs_newer_orbe"];
        assert!(newer["count"].as_u64().unwrap() > 0, "{args:?}: {json}");
        assert_eq!(
            newer["hint"], "curl -fsSL https://orbefab.com/orbe/install.sh | sh",
            "{args:?}: {json}"
        );
    }

    let (code, stdout, stderr) = run(project.path(), &["part", "5mm"], &registry);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(stderr.starts_with("error[part_format]:"), "{stderr}");
    assert!(stderr.contains("need"), "{stderr}");
    assert!(stderr.contains("a newer orbe"), "{stderr}");
    assert!(stderr.ends_with(UPDATE_HINT), "{stderr}");
}

/// A listing keeps every item this orbe reads and counts the ones it leaves out.
#[test]
fn a_listing_keeps_what_this_orbe_reads_and_counts_the_rest() {
    let dir = index_for_newer(|row| row["name"] == "led-5mm");
    let registry = file_template(dir.path());
    let project = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run(project.path(), &["search", "led"], &registry);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.contains("  led-3mm  "), "{stdout}");
    assert!(!stdout.contains("  led-5mm  "), "{stdout}");
    assert!(
        stdout.contains("\n1 more part or Block that matches needs a newer orbe\n"),
        "{stdout}"
    );
    assert!(stdout.ends_with(UPDATE_HINT), "{stdout}");

    let (code, stdout, stderr) = run(project.path(), &["search", "--json"], &registry);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let json: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["data"]["needs_newer_orbe"]["count"], 1, "{json}");
    assert!(
        json["data"]["groups"].as_array().unwrap().len() > 1,
        "{json}"
    );

    // Blocks all read, so the Block list says nothing more.
    let (code, stdout, stderr) = run(project.path(), &["blocks", "--json"], &registry);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let json: Value = serde_json::from_str(&stdout).unwrap();
    assert!(json["data"].get("needs_newer_orbe").is_none(), "{json}");
    assert!(
        !json["data"]["blocks"].as_array().unwrap().is_empty(),
        "{json}"
    );
}

#[test]
fn a_part_named_for_a_newer_orbe_is_not_written() {
    let (major, rest) = env!("CARGO_PKG_VERSION").split_once('.').unwrap();
    let (minor, patch) = rest.split_once('.').unwrap();
    let newer = format!("{major}.{minor}.{}", patch.parse::<u64>().unwrap() + 1);
    let (dir, _) = led_index(|row| {
        row["orbe"] = json!(newer);
    });
    let project = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run(
        project.path(),
        &["add", "led-5mm"],
        &file_template(dir.path()),
    );
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.starts_with("error[part_format]:"), "{stderr}");
    assert!(
        stderr.contains("`led-5mm`") && stderr.contains("needs a newer orbe. nothing was written"),
        "{stderr}"
    );
    assert!(
        stderr.contains("hint: curl -fsSL https://orbefab.com/orbe/install.sh | sh\n"),
        "{stderr}"
    );
    assert!(!project.path().join("parts").exists());
}

#[test]
fn a_part_in_a_newer_format_is_not_written() {
    let (_kept, reg) = cloned_registry();
    raise_part_format(&reg, "resistor-axial", 15);
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run(dir.path(), &["add", "resistor-axial"], &file_template(&reg));
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.starts_with("error[part_format]:"), "{stderr}");
    assert!(
        stderr.contains(
            "resistor-axial: format 15 is newer than this binary reads; this project needs a newer orbe. nothing was written\n"
        ),
        "{stderr}"
    );
    assert!(
        stderr.contains("hint: curl -fsSL https://orbefab.com/orbe/install.sh | sh\n"),
        "{stderr}"
    );
    assert!(!dir.path().join("parts").exists());
}

#[test]
fn a_part_whose_record_lists_no_part_file_is_not_written() {
    let (_kept, reg) = cloned_registry();
    rewrite_record(&reg, "resistor-axial", |record| {
        let files = record["files"].as_array_mut().unwrap();
        files.retain(|file| file["path"] != "part.jsonc");
        assert!(!files.is_empty());
    });
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_on(dir.path(), &["add", "resistor-axial"], &reg);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(
        stderr.starts_with(
            "error[registry]: resistor-axial: its record lists no part.jsonc, so this orbe cannot read the part. nothing was written\n"
        ),
        "{stderr}"
    );
    assert!(!dir.path().join("parts").exists());
}

#[test]
fn a_block_whose_part_needs_a_newer_orbe_is_not_written() {
    let (_kept, reg) = cloned_registry();
    raise_part_format(&reg, "trimmer-3362p", 15);
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run(
        dir.path(),
        &["add", "nano-light-comparator"],
        &file_template(&reg),
    );
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.starts_with("error[part_format]:"), "{stderr}");
    assert!(
        stderr.contains("trimmer-3362p: format 15 is newer than this binary reads"),
        "{stderr}"
    );
    assert!(stderr.contains("nothing was written"), "{stderr}");
    assert!(
        stderr.contains("hint: curl -fsSL https://orbefab.com/orbe/install.sh | sh\n"),
        "{stderr}"
    );
    assert!(!dir.path().join("parts").exists());
    assert!(!dir.path().join("scene.jsonc").exists());
}

#[test]
fn a_record_whose_size_or_hash_disagrees_names_the_url() {
    let (dir, url) = led_index(|row| {
        let bytes = row["bytes"].as_u64().unwrap();
        row["bytes"] = json!(bytes + 10);
    });
    let (code, stdout, stderr) = run(dir.path(), &["add", "led-5mm"], &file_template(dir.path()));
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.contains(&format!("{url} is ")) && stderr.contains("bytes, and its index row"),
        "{stderr}"
    );
    assert!(
        stderr.contains("hint: the file does not match its record\n"),
        "{stderr}"
    );
    assert!(!dir.path().join("parts").exists());

    let (dir, url) = led_index(|row| {
        let sha = row["sha256"].as_str().unwrap();
        let flipped = if sha.ends_with('0') { "1" } else { "0" };
        row["sha256"] = json!(format!("{}{flipped}", &sha[..sha.len() - 1]));
    });
    let (code, stdout, stderr) = run(dir.path(), &["add", "led-5mm"], &file_template(dir.path()));
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.contains(&format!("{url} SHA-256 is ")) && stderr.contains("and its index row"),
        "{stderr}"
    );
    assert!(
        stderr.contains("hint: the file does not match its record\n"),
        "{stderr}"
    );
}

#[test]
fn a_registry_that_returns_an_error_names_the_url() {
    for (status, hint) in [
        (
            403,
            "a proxy or sandbox may be blocking the registry; check, open and test work offline once parts are installed",
        ),
        (
            404,
            "the registry has no file there; check ORBE_REGISTRY if it is set",
        ),
    ] {
        let server = Server::bind(PathBuf::new(), Mode::Status(status));
        let dir = tempfile::tempdir().unwrap();
        let trust = server.trust();
        let env: Vec<(&str, &str)> = trust
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        let (code, stdout, stderr) =
            run_env(dir.path(), &["add", "led-5mm"], &server.template(), &env);
        assert_eq!(code, 1, "{status}: {stdout}{stderr}");
        assert!(
            stderr.contains(&format!(
                "error[registry]: https://127.0.0.1:{}/index.json returned HTTP {status}\n  hint: {hint}\n",
                server.port
            )),
            "{status}: {stderr}"
        );
    }
}

#[test]
fn an_unreachable_registry_names_the_index_url() {
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run(
        dir.path(),
        &["add", "led-5mm"],
        "https://127.0.0.1:1/{name}.json",
    );
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.contains(
            "error[registry]: https://127.0.0.1:1/index.json could not be reached\n  hint: check the network and run the command again\n"
        ),
        "{stderr}"
    );
}

#[test]
fn check_open_and_test_do_not_use_the_network() {
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run(
        dir.path(),
        &["add", "nano-button-led"],
        &registry_env::template(),
    );
    assert_eq!(code, 0, "{stdout}{stderr}");

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let registry = format!("http://127.0.0.1:{port}/{{name}}.json");
    let _close = Close(dir.path());
    let (code, stdout, stderr) = run(dir.path(), &["check", "scene.jsonc"], &registry);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let (code, stdout, stderr) = run(dir.path(), &["open"], &registry);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.starts_with("opened "), "{stdout}");
    let (code, stdout, stderr) = run(dir.path(), &["test"], &registry);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.contains("1 passed, 0 failed"), "{stdout}");
    let (code, _, _) = run(dir.path(), &["close"], &registry);
    assert_eq!(code, 0);
    match listener.accept() {
        Err(error) if error.kind() == ErrorKind::WouldBlock => {}
        other => panic!("check, open or test connected: {other:?}"),
    }
}

/// Every command that reads the catalog needs curl, so the hint names no one command.
#[test]
fn a_missing_curl_says_to_install_it() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("no-bin");
    fs::create_dir(&missing).unwrap();
    for args in [
        &["add", "led-5mm"][..],
        &["part", "led-5mm"],
        &["search", "led"],
    ] {
        let (code, stdout, stderr) = run_env(
            dir.path(),
            args,
            "https://127.0.0.1:1/{name}.json",
            &[("PATH", missing.to_str().unwrap())],
        );
        assert_eq!(code, 1, "{args:?}: {stdout}{stderr}");
        assert!(
            stderr.contains("could not be fetched, because curl is not on PATH"),
            "{args:?}: {stderr}"
        );
        assert!(
            stderr.contains("hint: install curl; orbe reaches the catalog with it\n"),
            "{args:?}: {stderr}"
        );
        assert!(!stderr.contains("orbe add"), "{args:?}: {stderr}");
    }
}

#[test]
fn a_named_part_keeps_its_latest_when_a_board_uses_an_older_one() {
    let (_tmp, reg) = cloned_registry();
    let old = led_version_used_by_nano(&reg);
    publish_led_0603(&reg, &old, "9.0.0");
    let template = format!("file://{}/{{name}}.json", reg.display());
    for order in [["nano-board", "led-0603"], ["led-0603", "nano-board"]] {
        let project = tempfile::tempdir().unwrap();
        let (code, stdout, stderr) = run(project.path(), &["add", order[0], order[1]], &template);
        assert_eq!(code, 0, "{order:?}\n{stdout}{stderr}");
        assert!(
            stdout.contains("wrote parts/led-0603 9.0.0\n"),
            "{order:?}\n{stdout}"
        );
        assert!(
            stdout.contains("wrote parts/nano-board "),
            "{order:?}\n{stdout}"
        );
        assert_eq!(
            declared_version(&project.path().join("parts/led-0603/part.jsonc")),
            "9.0.0",
            "{order:?}"
        );
        assert_eq!(
            declared_version(
                &project
                    .path()
                    .join("parts/nano-board/parts/led-0603/part.jsonc")
            ),
            old,
            "{order:?}"
        );
    }
}

#[test]
fn a_part_can_hold_two_versions_of_one_grandchild() {
    let (_tmp, reg) = cloned_registry();
    let index: Value = serde_json::from_slice(&fs::read(reg.join("index.json")).unwrap()).unwrap();
    let names: Vec<&str> = index["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert!(!names.contains(&"led-holder"), "{names:?}");
    assert!(!names.contains(&"two-leds"), "{names:?}");
    let old = led_version_used_by_nano(&reg);
    publish_led_0603(&reg, &old, "9.0.0");
    let nano = highest_version(&reg, "nano-board");
    add_part_from_led(&reg, "led-holder", "0.1.0", &["led-0603@9.0.0".to_string()]);
    add_part_from_led(
        &reg,
        "two-leds",
        "0.1.0",
        &[format!("nano-board@{nano}"), "led-holder@0.1.0".to_string()],
    );
    let template = format!("file://{}/{{name}}.json", reg.display());
    let project = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run(project.path(), &["add", "two-leds"], &template);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.contains("wrote parts/two-leds 0.1.0\n"), "{stdout}");
    assert_eq!(
        declared_version(
            &project
                .path()
                .join("parts/two-leds/parts/nano-board/parts/led-0603/part.jsonc")
        ),
        old
    );
    assert_eq!(
        declared_version(
            &project
                .path()
                .join("parts/two-leds/parts/led-holder/parts/led-0603/part.jsonc")
        ),
        "9.0.0"
    );
}

/// `orbe search` asks for the index compressed, as the site serves it, and reads it decoded.
#[test]
fn search_asks_for_the_index_compressed_and_reads_it() {
    let server = Server::bind(registry_env::dir().to_path_buf(), Mode::Gzip);
    let trust = server.trust();
    let env: Vec<(&str, &str)> = trust
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_env(dir.path(), &["search", "led"], &server.template(), &env);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.contains("led-5mm"), "{stdout}");
    let paths = server.paths();
    let index = paths
        .iter()
        .find(|line| line.starts_with("/index.json "))
        .unwrap_or_else(|| panic!("no index request: {paths:?}"));
    assert!(index.contains("gzip"), "{index}");
}

#[test]
fn fetched_files_match_the_registry_and_a_cached_copy_is_reused() {
    let registry = registry_env::dir();
    let server = Server::bind(registry.to_path_buf(), Mode::Observe);
    let cache = tempfile::tempdir().unwrap();
    let cache_home = cache.path().display().to_string();
    let trust = server.trust();
    let mut env: Vec<(&str, &str)> = trust
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    env.push(("XDG_CACHE_HOME", cache_home.as_str()));

    let first = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_env(
        first.path(),
        &["add", "nano-board"],
        &server.template(),
        &env,
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    let inflight = server.max_inflight();
    assert!((2..=8).contains(&inflight), "in flight {inflight}");
    let paths = server.paths();
    let mut once = BTreeSet::new();
    for path in &paths {
        assert!(once.insert(path.clone()), "fetched twice: {path}");
    }
    // A connection is kept for the files after its first.
    let connections = server.connections();
    assert!(
        connections < paths.len(),
        "{connections} connections for {} requests",
        paths.len()
    );
    assert!(paths.iter().any(|path| path.ends_with("/index.json")));
    let files: Vec<&String> = paths
        .iter()
        .filter(|path| path.contains("/files/"))
        .collect();
    assert!(files.len() >= 2, "{paths:?}");
    assert_parts_match(first.path(), registry);

    server.clear_paths();
    let second = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_env(
        second.path(),
        &["add", "nano-board"],
        &server.template(),
        &env,
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    let again = server.paths();
    assert_eq!(again.len(), 1, "{again:?}");
    assert!(again[0].ends_with("/index.json"), "{again:?}");
    assert_parts_match(second.path(), registry);

    // `orbe part` reads the project's own copy, and fetches only the index, for its notice.
    server.clear_paths();
    let (code, stdout, stderr) = run_env(
        second.path(),
        &["part", "nano-board"],
        &server.template(),
        &env,
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(
        stdout.starts_with("parts/nano-board: as published\n"),
        "{stdout}"
    );
    let paths = server.paths();
    assert_eq!(paths.len(), 1, "{paths:?}");
    assert!(paths[0].ends_with("/index.json"), "{paths:?}");

    let part_sha = file_sha(registry, "nano-board", "part.jsonc");
    server.clear_paths();
    let elsewhere = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_env(
        elsewhere.path(),
        &["part", "nano-board"],
        &server.template(),
        &env,
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    let part_paths = server.paths();
    assert!(
        part_paths.iter().any(|path| path.ends_with("/index.json")),
        "{part_paths:?}"
    );
    assert!(
        part_paths.iter().all(|path| !path.contains(&part_sha)),
        "{part_paths:?}"
    );

    let sha = files[0].rsplit('/').next().unwrap();
    let kept = files[1].rsplit('/').next().unwrap();
    let cached = cache.path().join("orbe").join("files").join(sha);
    assert!(cached.is_file(), "{}", cached.display());
    write_same_length_wrong_bytes(&cached);
    server.clear_paths();
    let third = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_env(
        third.path(),
        &["add", "nano-board"],
        &server.template(),
        &env,
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    let refetched = server.paths();
    assert!(
        refetched.iter().any(|path| path.contains(sha)),
        "{refetched:?}"
    );
    assert!(
        refetched.iter().all(|path| !path.contains(kept)),
        "{refetched:?}"
    );
    assert_parts_match(third.path(), registry);

    let kept_path = cache.path().join("orbe").join("files").join(kept);
    let aside = cache
        .path()
        .join("orbe")
        .join("files")
        .join(format!("{kept}-real"));
    fs::rename(&kept_path, &aside).unwrap();
    symlink(&aside, &kept_path).unwrap();
    server.clear_paths();
    let fourth = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_env(
        fourth.path(),
        &["add", "nano-board"],
        &server.template(),
        &env,
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    let linked = server.paths();
    assert!(linked.iter().any(|path| path.contains(kept)), "{linked:?}");
    assert!(linked.iter().all(|path| !path.contains(sha)), "{linked:?}");
    assert_parts_match(fourth.path(), registry);
}

/// Trusts the test server and keeps the cache in `cache`, so every file is asked for.
fn fresh_env(server: &Server, cache: &Path) -> Vec<(&'static str, String)> {
    let cert = server.cert.display().to_string();
    vec![
        ("SSL_CERT_FILE", cert.clone()),
        ("CURL_CA_BUNDLE", cert),
        ("XDG_CACHE_HOME", cache.display().to_string()),
    ]
}

fn add_from(server: &Server, id: &str, env: &[(&str, &str)]) -> tempfile::TempDir {
    let cache = tempfile::tempdir().unwrap();
    let mut all = fresh_env(server, cache.path());
    all.extend(env.iter().map(|(key, value)| (*key, value.to_string())));
    let all: Vec<(&str, &str)> = all
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_env(dir.path(), &["add", id], &server.template(), &all);
    assert_eq!(code, 0, "{stdout}{stderr}");
    dir
}

#[test]
fn a_server_that_answers_only_a_connections_first_request_still_installs() {
    let registry = registry_env::dir();
    for answer in ["500", "stale"] {
        let server = Server::bind(registry.to_path_buf(), Mode::AfterFirst(answer));
        let dir = add_from(&server, "nano-board", &[]);
        assert_parts_match(dir.path(), registry);
    }
}

/// The largest file is the first one its `curl` run asks for, beside others.
#[test]
fn a_file_a_shared_run_stops_waiting_for_is_asked_for_alone() {
    let registry = registry_env::dir();
    let index: Value =
        serde_json::from_slice(&fs::read(registry.join("index.json")).unwrap()).unwrap();
    let row = index["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "nano-led-fade")
        .unwrap();
    let record: Value =
        serde_json::from_slice(&fs::read(registry.join(row["url"].as_str().unwrap())).unwrap())
            .unwrap();
    let largest = record["files"]
        .as_array()
        .unwrap()
        .iter()
        .max_by_key(|file| file["bytes"].as_u64())
        .unwrap();
    let largest = largest["url"].as_str().unwrap().to_string();

    let server = Server::bind(registry.to_path_buf(), Mode::QuietOnce(largest.clone()));
    add_from(&server, "nano-led-fade", &[]);
    let asked = server
        .paths()
        .iter()
        .filter(|path| path.ends_with(&largest))
        .count();
    assert_eq!(asked, 2, "{largest}");
}

/// A `PATH` whose `curl` is the real one, with each argument changed as the `case` arms in
/// `arms` say, and the folder it stands in.
fn changed_curl(arms: &str) -> (tempfile::TempDir, String) {
    let path = std::env::var_os("PATH").unwrap();
    let real = std::env::split_paths(&path)
        .map(|dir| dir.join("curl"))
        .find(|curl| curl.is_file())
        .expect("curl on PATH");
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("curl");
    fs::write(
        &script,
        format!(
            r#"#!/bin/sh
n=$#
while [ $n -gt 0 ]; do
    arg=$1
    shift
    case $arg in
    {arms}
    esac
    set -- "$@" "$arg"
    n=$((n - 1))
done
exec '{}' "$@"
"#,
            real.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let mut dirs = vec![dir.path().to_path_buf()];
    dirs.extend(std::env::split_paths(&path));
    let path = std::env::join_paths(dirs).unwrap();
    (dir, path.into_string().unwrap())
}

/// macOS 11 ships curl 7.64, which writes nothing for a `--write-out` variable added since.
#[test]
fn an_old_curl_installs_too() {
    let registry = registry_env::dir();
    let server = Server::bind(registry.to_path_buf(), Mode::Observe);
    let (_old, path) = changed_curl(
        r#"*'%{'*) arg=$(printf %s "$arg" | sed -E \
        -e 's/%\{(response_code|url_effective|redirect_url)\}/@\1@/g' \
        -e 's/%\{[a-z_]*\}//g' \
        -e 's/@([a-z_]+)@/%{\1}/g') ;;"#,
    );
    let dir = add_from(&server, "nano-board", &[("PATH", &path)]);
    assert_parts_match(dir.path(), registry);
}

/// Each `curl` run waits 1 or 2 seconds here, not 10 or 60.
#[test]
fn a_server_that_stops_answering_is_not_waited_for_again_for_each_file() {
    let answers = 20;
    let server = Server::bind(registry_env::dir().to_path_buf(), Mode::QuietAfter(answers));
    let (_quick, path) = changed_curl("10) arg=1 ;;\n    60) arg=2 ;;");
    let cache = tempfile::tempdir().unwrap();
    let mut env = fresh_env(&server, cache.path());
    env.push(("PATH", path));
    let env: Vec<(&str, &str)> = env
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let args = ["add", "nano-led-fade"];
    let (code, stdout, stderr) = run_env(dir.path(), &args, &server.template(), &env);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(stderr.contains("could not be reached"), "{stderr}");
    // Eight runs at once each wait for one file, and then for that file alone.
    let asked = server.paths().len();
    assert!(asked <= answers + 16, "{asked} requests");
}

#[test]
fn a_warm_add_and_part_fetch_only_the_index_and_a_bad_record_is_fetched_again() {
    let registry = registry_env::dir();
    let server = Server::bind(registry.to_path_buf(), Mode::Observe);
    let cache = tempfile::tempdir().unwrap();
    let cache_home = cache.path().display().to_string();
    let trust = server.trust();
    let mut env: Vec<(&str, &str)> = trust
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    env.push(("XDG_CACHE_HOME", cache_home.as_str()));

    let first = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) =
        run_env(first.path(), &["add", "led-5mm"], &server.template(), &env);
    assert_eq!(code, 0, "{stdout}{stderr}");
    server.clear_paths();
    let second = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) =
        run_env(second.path(), &["add", "led-5mm"], &server.template(), &env);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let warm_add = server.paths();
    assert_eq!(warm_add.len(), 1, "{warm_add:?}");
    assert!(warm_add[0].ends_with("/index.json"), "{warm_add:?}");

    let sha = record_sha(registry, "led-5mm");
    let cached = cache.path().join("orbe").join("files").join(&sha);
    assert!(cached.is_file(), "{}", cached.display());
    write_same_length_wrong_bytes(&cached);
    server.clear_paths();
    let third = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) =
        run_env(third.path(), &["add", "led-5mm"], &server.template(), &env);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let refetched = server.paths();
    assert!(
        refetched
            .iter()
            .any(|path| path.contains("led-5mm%40") || path.contains("led-5mm@")),
        "{refetched:?}"
    );
    assert!(
        refetched.iter().all(|path| !path.contains("/files/")),
        "{refetched:?}"
    );
    assert_parts_match(third.path(), registry);

    let part_cache = tempfile::tempdir().unwrap();
    let part_home = part_cache.path().display().to_string();
    let mut part_env: Vec<(&str, &str)> = trust
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    part_env.push(("XDG_CACHE_HOME", part_home.as_str()));
    let project = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_env(
        project.path(),
        &["part", "led-5mm"],
        &server.template(),
        &part_env,
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    server.clear_paths();
    let (code, stdout, stderr) = run_env(
        project.path(),
        &["part", "led-5mm"],
        &server.template(),
        &part_env,
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    let warm_part = server.paths();
    assert_eq!(warm_part.len(), 1, "{warm_part:?}");
    assert!(warm_part[0].ends_with("/index.json"), "{warm_part:?}");
}

#[test]
fn a_file_url_that_is_not_its_hash_is_refused_before_it_is_fetched() {
    let (_tmp, reg) = cloned_registry();
    let version = highest_version(&reg, "led-5mm");
    let record_name = format!("led-5mm@{version}.json");
    let mut record: Value =
        serde_json::from_slice(&fs::read(reg.join(&record_name)).unwrap()).unwrap();
    let file = record["files"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|file| file["path"] == "part.jsonc")
        .unwrap();
    let sha = file["sha256"].as_str().unwrap().to_string();
    file["url"] = json!("https://other.host/secret");
    let body = serde_json::to_vec(&record).unwrap();
    let record_sha = sha256_hex(&body);
    write_fresh(&reg.join(&record_name), &body);
    let mut index: Value =
        serde_json::from_slice(&fs::read(reg.join("index.json")).unwrap()).unwrap();
    let row = index["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["name"] == "led-5mm" && row["version"] == version)
        .unwrap();
    row["sha256"] = json!(record_sha);
    row["bytes"] = json!(body.len());
    write_fresh(
        &reg.join("index.json"),
        &serde_json::to_vec(&index).unwrap(),
    );

    let server = Server::bind(reg, Mode::Observe);
    let bin = tempfile::tempdir().unwrap();
    let log = bin.path().join("curl-log");
    let real_curl =
        String::from_utf8(Command::new("which").arg("curl").output().unwrap().stdout).unwrap();
    let real_curl = real_curl.trim();
    let curl = bin.path().join("curl");
    fs::write(
        &curl,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> {}\nexec {real_curl} \"$@\"\n",
            log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    let cache = tempfile::tempdir().unwrap();
    let cache_home = cache.path().display().to_string();
    let path_for_env = path;
    let trust = server.trust();
    let mut env: Vec<(&str, &str)> = trust
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    env.push(("XDG_CACHE_HOME", cache_home.as_str()));
    env.push(("PATH", path_for_env.as_str()));

    let project = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_env(
        project.path(),
        &["add", "led-5mm"],
        &server.template(),
        &env,
    );
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.contains("lists `part.jsonc` at `https://other.host/secret`"),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("and the file's url is `files/{sha}`")),
        "{stderr}"
    );
    let paths = server.paths();
    assert!(
        paths.iter().all(|path| !path.contains("/files/")),
        "{paths:?}"
    );
    let curled = fs::read_to_string(&log).unwrap_or_default();
    assert!(!curled.contains("other.host"), "{curled}");
    assert!(!project.path().join("parts").exists());
}

#[test]
fn a_relative_cache_dir_is_ignored() {
    let project = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let home_dir = home.path().display().to_string();
    let (code, stdout, stderr) = run_env(
        project.path(),
        &["add", "led-5mm"],
        &registry_env::template(),
        &[
            ("XDG_CACHE_HOME", "relative-cache"),
            ("HOME", home_dir.as_str()),
        ],
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(!project.path().join("relative-cache").exists());
    let fallback = if cfg!(target_os = "macos") {
        home.path().join("Library/Caches/orbe/files")
    } else {
        home.path().join(".cache/orbe/files")
    };
    assert!(fallback.is_dir(), "{}", fallback.display());
}

#[test]
fn a_cache_that_cannot_be_created_still_installs() {
    let project = tempfile::tempdir().unwrap();
    let blocked = project.path().join("not-a-directory");
    fs::write(&blocked, b"x").unwrap();
    let home = blocked.display().to_string();
    let (code, stdout, stderr) = run_env(
        project.path(),
        &["add", "led-5mm"],
        &registry_env::template(),
        &[("XDG_CACHE_HOME", home.as_str())],
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(project.path().join("parts/led-5mm/part.jsonc").is_file());
    assert_parts_match(project.path(), registry_env::dir());
}

fn write_same_length_wrong_bytes(path: &Path) {
    let mut bytes = fs::read(path).unwrap();
    assert!(!bytes.is_empty(), "{}", path.display());
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(path, bytes).unwrap();
}

fn assert_parts_match(project: &Path, registry: &Path) {
    let mut dirs = Vec::new();
    collect_part_dirs(&project.join("parts"), &mut dirs);
    assert!(!dirs.is_empty(), "{}", project.display());
    for dir in dirs {
        let id = dir.file_name().unwrap().to_str().unwrap();
        let version = declared_version(&dir.join("part.jsonc"));
        let record: Value = serde_json::from_slice(
            &fs::read(registry.join(format!("{id}@{version}.json")))
                .unwrap_or_else(|error| panic!("{id}@{version}: {error}")),
        )
        .unwrap();
        for file in record["files"].as_array().unwrap() {
            let rel = file["path"].as_str().unwrap();
            let sha = file["sha256"].as_str().unwrap();
            let got = fs::read(dir.join(rel)).unwrap_or_else(|error| panic!("{id} {rel}: {error}"));
            let want = fs::read(registry.join("files").join(sha)).unwrap();
            assert_eq!(got, want, "{id} {rel}");
        }
    }
}

fn collect_part_dirs(root: &Path, dirs: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if path.join("part.jsonc").is_file() {
            dirs.push(path.clone());
        }
        collect_part_dirs(&path, dirs);
    }
}

fn record_sha(registry: &Path, name: &str) -> String {
    let version = highest_version(registry, name);
    let index: Value =
        serde_json::from_slice(&fs::read(registry.join("index.json")).unwrap()).unwrap();
    index["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name && row["version"] == version)
        .unwrap()["sha256"]
        .as_str()
        .unwrap()
        .to_string()
}

fn file_sha(registry: &Path, id: &str, path: &str) -> String {
    let version = highest_version(registry, id);
    let record: Value =
        serde_json::from_slice(&fs::read(registry.join(format!("{id}@{version}.json"))).unwrap())
            .unwrap();
    record["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap()["sha256"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A private registry. Its files are hard links to the shared build, so a change
/// goes through [`write_fresh`], which unlinks a path before writing it.
fn cloned_registry() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("reg");
    link_tree(registry_env::dir(), &dest);
    (tmp, dest)
}

fn link_tree(from: &Path, to: &Path) {
    fs::create_dir(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            link_tree(&entry.path(), &target);
        } else {
            fs::hard_link(entry.path(), target).unwrap();
        }
    }
}

fn led_version_used_by_nano(reg: &Path) -> String {
    let version = highest_version(reg, "nano-board");
    let record: Value =
        serde_json::from_slice(&fs::read(reg.join(format!("nano-board@{version}.json"))).unwrap())
            .unwrap();
    record["registryDependencies"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|dep| dep.as_str().unwrap().strip_prefix("led-0603@"))
        .expect("nano-board uses led-0603")
        .to_string()
}

fn highest_version(reg: &Path, name: &str) -> String {
    let index: Value = serde_json::from_slice(&fs::read(reg.join("index.json")).unwrap()).unwrap();
    index["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["name"] == name)
        .max_by_key(|row| version_tuple(row["version"].as_str().unwrap()))
        .unwrap()["version"]
        .as_str()
        .unwrap()
        .to_string()
}

fn version_tuple(text: &str) -> (u64, u64, u64) {
    let mut parts = text.split('.');
    (
        parts.next().unwrap().parse().unwrap(),
        parts.next().unwrap().parse().unwrap(),
        parts.next().unwrap().parse().unwrap(),
    )
}

/// Publishes `led-0603` at `new`, with that version written into its `part.jsonc`.
fn publish_led_0603(reg: &Path, old: &str, new: &str) {
    let path = reg.join(format!("led-0603@{old}.json"));
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let files = record["files"].as_array_mut().unwrap();
    let part = files
        .iter_mut()
        .find(|file| file["path"] == "part.jsonc")
        .unwrap();
    let old_sha = part["sha256"].as_str().unwrap().to_string();
    let bytes = fs::read(reg.join("files").join(&old_sha)).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let from = format!("\"version\": \"{old}\"");
    assert_eq!(text.matches(&from).count(), 1, "{text}");
    let text = text.replacen(&from, &format!("\"version\": \"{new}\""), 1);
    let bytes = text.into_bytes();
    let sha = sha256_hex(&bytes);
    fs::write(reg.join("files").join(&sha), &bytes).unwrap();
    part["sha256"] = json!(sha);
    part["bytes"] = json!(bytes.len());
    part["url"] = json!(format!("files/{sha}"));
    let mut folder = BTreeMap::new();
    for file in record["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap().to_string();
        let sha = file["sha256"].as_str().unwrap();
        folder.insert(path, fs::read(reg.join("files").join(sha)).unwrap());
    }
    record["hash"] = json!(folder_hash(&folder));
    record["version"] = json!(new);
    write_record(reg, "led-0603", new, &record);
}

/// A part whose files are `led-0603`'s, so the folder hash stays, and whose record depends on `deps`.
fn add_part_from_led(reg: &Path, name: &str, version: &str, deps: &[String]) {
    let source = highest_version(reg, "led-0603");
    let mut record: Value =
        serde_json::from_slice(&fs::read(reg.join(format!("led-0603@{source}.json"))).unwrap())
            .unwrap();
    record["name"] = json!(name);
    record["version"] = json!(version);
    record["registryDependencies"] = json!(deps);
    write_record(reg, name, version, &record);
}

/// Rewrites `name`'s newest `part.jsonc` to part format `format` and the hashes that cover it.
fn raise_part_format(reg: &Path, name: &str, format: u32) {
    let version = highest_version(reg, name);
    let path = reg.join(format!("{name}@{version}.json"));
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let part = record["files"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|file| file["path"] == "part.jsonc")
        .unwrap();
    let old_sha = part["sha256"].as_str().unwrap().to_string();
    let text = String::from_utf8(fs::read(reg.join("files").join(&old_sha)).unwrap()).unwrap();
    let key = "\"format\": ";
    let at = text.find(key).unwrap() + key.len();
    let end = text[at..]
        .find(|c: char| !c.is_ascii_digit())
        .map_or(text.len(), |n| at + n);
    let bytes = format!("{}{format}{}", &text[..at], &text[end..]).into_bytes();
    let sha = sha256_hex(&bytes);
    fs::write(reg.join("files").join(&sha), &bytes).unwrap();
    part["sha256"] = json!(sha);
    part["bytes"] = json!(bytes.len());
    part["url"] = json!(format!("files/{sha}"));
    let mut folder = BTreeMap::new();
    for file in record["files"].as_array().unwrap() {
        let rel = file["path"].as_str().unwrap().to_string();
        let file_sha = file["sha256"].as_str().unwrap();
        folder.insert(rel, fs::read(reg.join("files").join(file_sha)).unwrap());
    }
    record["hash"] = json!(folder_hash(&folder));
    let body = serde_json::to_vec(&record).unwrap();
    let record_sha = sha256_hex(&body);
    write_fresh(&path, &body);
    let mut index: Value =
        serde_json::from_slice(&fs::read(reg.join("index.json")).unwrap()).unwrap();
    let row = index["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["name"] == name && row["version"] == version)
        .unwrap();
    row["sha256"] = json!(record_sha);
    row["bytes"] = json!(body.len());
    write_fresh(
        &reg.join("index.json"),
        &serde_json::to_vec(&index).unwrap(),
    );
}

fn write_record(reg: &Path, name: &str, version: &str, record: &Value) {
    let body = serde_json::to_vec(record).unwrap();
    let sha = sha256_hex(&body);
    let url = format!("{name}@{version}.json");
    write_fresh(&reg.join(&url), &body);
    let mut index: Value =
        serde_json::from_slice(&fs::read(reg.join("index.json")).unwrap()).unwrap();
    let mut row = index["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "led-0603")
        .unwrap()
        .clone();
    row["name"] = json!(name);
    row["version"] = json!(version);
    row["url"] = json!(url);
    row["sha256"] = json!(sha);
    row["bytes"] = json!(body.len());
    index["items"].as_array_mut().unwrap().push(row);
    write_fresh(
        &reg.join("index.json"),
        &serde_json::to_vec(&index).unwrap(),
    );
}

fn write_fresh(path: &Path, bytes: &[u8]) {
    if path.exists() {
        fs::remove_file(path).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn folder_hash(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut lines = String::new();
    for (path, bytes) in files {
        lines.push_str(&sha256_hex(bytes));
        lines.push_str("  ");
        lines.push_str(path);
        lines.push('\n');
    }
    format!("sha256:{}", sha256_hex(lines.as_bytes()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut child = Command::new("sha256sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(bytes).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

fn declared_version(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap();
    let key = "\"version\": \"";
    let at = text
        .find(key)
        .unwrap_or_else(|| panic!("{}", path.display()));
    let rest = &text[at + key.len()..];
    rest[..rest.find('"').unwrap()].to_string()
}

/// Rewrites the newest record of `name` with `edit`, then the folder hash and the index row
/// that cover it, so only the check under test can refuse it.
fn rewrite_record(reg: &Path, name: &str, edit: impl FnOnce(&mut Value)) {
    let version = highest_version(reg, name);
    let path = reg.join(format!("{name}@{version}.json"));
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    edit(&mut record);
    let mut folder = BTreeMap::new();
    for file in record["files"].as_array().unwrap() {
        let rel = file["path"].as_str().unwrap().to_string();
        let sha = file["sha256"].as_str().unwrap();
        folder.insert(rel, fs::read(reg.join("files").join(sha)).unwrap());
    }
    record["hash"] = json!(folder_hash(&folder));
    let body = serde_json::to_vec(&record).unwrap();
    write_fresh(&path, &body);
    edit_index(reg, |index| {
        let row = index["items"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["name"] == name && row["version"] == version.as_str())
            .unwrap();
        row["sha256"] = json!(sha256_hex(&body));
        row["bytes"] = json!(body.len());
    });
}

fn edit_index(reg: &Path, edit: impl FnOnce(&mut Value)) {
    let mut index: Value =
        serde_json::from_slice(&fs::read(reg.join("index.json")).unwrap()).unwrap();
    edit(&mut index);
    write_fresh(
        &reg.join("index.json"),
        &serde_json::to_vec(&index).unwrap(),
    );
}

/// Stores `bytes` and lists them at `rel` in `record`, in place of a file already there.
fn put_file(reg: &Path, record: &mut Value, rel: &str, bytes: &[u8]) {
    let sha = sha256_hex(bytes);
    write_fresh(&reg.join("files").join(&sha), bytes);
    let files = record["files"].as_array_mut().unwrap();
    files.retain(|file| file["path"] != rel);
    files.push(json!({
        "path": rel,
        "url": format!("files/{sha}"),
        "sha256": sha,
        "bytes": bytes.len(),
        "license": "MIT",
    }));
}

fn stored_file(reg: &Path, record: &Value, rel: &str) -> String {
    let file = record["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == rel)
        .unwrap();
    let sha = file["sha256"].as_str().unwrap();
    String::from_utf8(fs::read(reg.join("files").join(sha)).unwrap()).unwrap()
}

/// Runs orbe against `reg` in `dir` with a cache of its own.
fn run_on(dir: &Path, args: &[&str], reg: &Path) -> (i32, String, String) {
    let cache = tempfile::tempdir().unwrap();
    let home = cache.path().display().to_string();
    run_env(
        dir,
        args,
        &file_template(reg),
        &[("XDG_CACHE_HOME", home.as_str())],
    )
}

fn is_empty(dir: &Path) -> bool {
    fs::read_dir(dir).unwrap().next().is_none()
}

/// A Block writes only the files a Block ships. Each of these reaches an editor, an agent or
/// CI from a project folder, so the record is refused and nothing is written. A folder of a
/// Block's own part ships only with the preview gate open, so this orbe refuses it the same
/// way, in any case.
#[test]
fn a_block_that_lists_a_file_a_block_does_not_ship_writes_nothing() {
    for rel in [
        ".claude/settings.json",
        ".mcp.json",
        "CLAUDE.md",
        ".vscode/settings.json",
        ".github/workflows/ci.yml",
        "case/part.jsonc",
        "case/case.glb",
        "PARTS/part.jsonc",
    ] {
        let (_tmp, reg) = cloned_registry();
        rewrite_record(&reg, "nano-button-led", |record| {
            put_file(&reg, record, rel, b"{}\n");
        });
        let project = tempfile::tempdir().unwrap();
        let (code, stdout, stderr) = run_on(project.path(), &["add", "nano-button-led"], &reg);
        assert_eq!(code, 1, "{rel}: {stdout}{stderr}");
        assert!(
            stderr.contains(&format!(
                "lists `{rel}`, and a Block ships only block.jsonc, scene.jsonc, README.md, firmware/NOTICE"
            )),
            "{rel}: {stderr}"
        );
        assert!(is_empty(project.path()), "{rel}: something was written");
    }
}

/// A record the disk cannot hold as written, with a name too long for it, a name that is a
/// file and a folder at once, or two folders one case apart, which a disk that ignores case
/// holds as one, is refused before anything is written.
#[test]
fn a_block_whose_files_cannot_all_be_written_writes_nothing() {
    let long = format!("build/{}.hex", "a".repeat(300));
    for (rel, said) in [
        (
            long.as_str(),
            "a name longer than the 255 bytes a disk holds",
        ),
        (
            "firmware/NOTICE/x.ino",
            "lists `firmware/NOTICE` as a file and `firmware/NOTICE/x.ino` inside it as a folder",
        ),
        (
            "firmware/SKETCH/b.ino",
            "lists `firmware/sketch/a.ino` and `firmware/SKETCH/b.ino`, and a disk that ignores case holds the folder `firmware/sketch/` and the folder `firmware/SKETCH/` at one name",
        ),
    ] {
        let (_tmp, reg) = cloned_registry();
        rewrite_record(&reg, "nano-button-led", |record| {
            put_file(&reg, record, "firmware/NOTICE", b"notice\n");
            put_file(&reg, record, "firmware/sketch/a.ino", b"x\n");
            put_file(&reg, record, rel, b"x\n");
        });
        let project = tempfile::tempdir().unwrap();
        let (code, stdout, stderr) = run_on(project.path(), &["add", "nano-button-led"], &reg);
        assert_eq!(code, 1, "{rel}: {stdout}{stderr}");
        assert!(stderr.contains(said), "{rel}: {stderr}");
        assert!(is_empty(project.path()), "{rel}: something was written");
    }
}

/// Text from a registry that holds a control character is refused, and the refusal never
/// prints it: in a record, in an index row, escaped in a part file, or in a Block's README.
#[test]
fn registry_text_with_a_control_character_is_refused_and_never_printed() {
    const ESC: &str = "\u{1b}]0;TITLE\u{7}\u{1b}[2J\u{1b}[31mrun this";
    let refused = |dir: &Path, args: &[&str], reg: &Path, says: &str| {
        let (code, stdout, stderr) = run_on(dir, args, reg);
        assert_eq!(code, 1, "{args:?}: {stdout}{stderr}");
        assert!(stderr.contains(says), "{args:?}: {stderr}");
        for printed in [&stdout, &stderr] {
            assert!(
                printed.chars().all(|c| !c.is_control() || c == '\n'),
                "{args:?}: {printed:?}"
            );
        }
        for json in [false, true] {
            let mut args = args.to_vec();
            if json {
                args.push("--json");
            }
            let (_, stdout, _) = run_on(dir, &args, reg);
            assert!(!stdout.contains('\u{1b}'), "{args:?}: {stdout:?}");
        }
    };

    let (_tmp, reg) = cloned_registry();
    rewrite_record(&reg, "led-5mm", |record| record["description"] = json!(ESC));
    let project = tempfile::tempdir().unwrap();
    let says = "holds a control character in `description`, and registry text holds none but newline and tab";
    refused(project.path(), &["part", "led-5mm"], &reg, says);
    refused(project.path(), &["add", "led-5mm"], &reg, says);
    assert!(is_empty(project.path()));

    let (_tmp, reg) = cloned_registry();
    edit_index(&reg, |index| {
        let row = index["items"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["name"] == "led-5mm")
            .unwrap();
        row["description"] = json!(ESC);
    });
    refused(
        project.path(),
        &["search", "led"],
        &reg,
        "holds a control character in `items[",
    );

    let (_tmp, reg) = cloned_registry();
    rewrite_record(&reg, "led-5mm", |record| {
        let text = stored_file(&reg, record, "part.jsonc");
        let text = text.replacen("\"title\": \"", "\"title\": \"\\u001b[2J", 1);
        put_file(&reg, record, "part.jsonc", text.as_bytes());
    });
    refused(
        project.path(),
        &["add", "led-5mm"],
        &reg,
        "is `part.jsonc`, which holds a control character in `title`",
    );
    assert!(is_empty(project.path()));

    let (_tmp, reg) = cloned_registry();
    rewrite_record(&reg, "nano-button-led", |record| {
        let text = stored_file(&reg, record, "README.md");
        put_file(
            &reg,
            record,
            "README.md",
            format!("{ESC}\n{text}").as_bytes(),
        );
    });
    refused(
        project.path(),
        &["add", "nano-button-led"],
        &reg,
        "is `README.md`, which holds a control character, and registry text holds none but newline and tab",
    );
    assert!(is_empty(project.path()));

    let (_tmp, reg) = cloned_registry();
    rewrite_record(&reg, "nano-button-led", |record| {
        let text = stored_file(&reg, record, "firmware/LICENSE-runtime");
        assert!(
            text.contains('\u{c}'),
            "the GCC licence text breaks its pages"
        );
        put_file(
            &reg,
            record,
            "firmware/LICENSE-runtime",
            format!("{text}{ESC}\n").as_bytes(),
        );
    });
    refused(
        project.path(),
        &["add", "nano-button-led"],
        &reg,
        "is `firmware/LICENSE-runtime`, which holds a control character, and a licence holds none but newline, tab and form feed",
    );
    assert!(is_empty(project.path()));
}

/// Runs orbe against `reg` in `dir` with a cache of its own, and kills it after `limit`. The
/// code is `None` when it ran out of time or a signal ended it.
#[expect(
    clippy::disallowed_methods,
    reason = "the limit stops a run that would not end"
)]
fn run_within(
    dir: &Path,
    args: &[&str],
    reg: &Path,
    limit: Duration,
) -> (Option<i32>, String, String) {
    let cache = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_orbe"))
        .args(args)
        .current_dir(dir)
        .env("ORBE_REGISTRY", file_template(reg))
        .env("XDG_CACHE_HOME", cache.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > limit {
            child.kill().unwrap();
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().unwrap();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The processor time `orbe part` gets in
/// [`a_record_of_many_dependencies_is_read_in_time_or_refused_at_once`] to read the record of
/// 1000 dependencies. A debug build uses about 8 seconds of it on an idle machine and about 18
/// with every core busy, and about 40 when it checks the index once per dependency again.
#[cfg(target_os = "linux")]
const READ_CPU_SECONDS: u64 = 30;

/// The processor time a command gets there to refuse the record of 1001 dependencies. Reading
/// and checking the index takes about 3 seconds of it on an idle machine and 7 to 10 with every
/// core busy.
#[cfg(target_os = "linux")]
const REFUSE_CPU_SECONDS: u64 = 15;

/// How many times the processor time of a refusal the read of 1000 dependencies may use there.
/// Both read and check the same index of 10000 rows, so they slow down together on a slower or
/// busier machine, and the read takes 2.0 to 2.7 times the refusal, idle and with every core
/// busy. This is 1.5 times the most of that. A read that checks the index once per dependency
/// again takes about 13 times the refusal, so it fails here on a machine of any speed, where
/// [`READ_CPU_SECONDS`] stops it only on a machine as slow as the one that measured it.
#[cfg(target_os = "linux")]
const READ_PER_REFUSAL: u32 = 4;

/// The wall time [`run_on_cpu`] gives a command. One that runs this long without using up its
/// processor time is blocked, as on a lock no thread releases, and is killed so the test ends.
#[cfg(target_os = "linux")]
const WALL_SECONDS: u64 = 600;

/// What one command did under [`run_on_cpu`].
#[cfg(target_os = "linux")]
struct CpuRun {
    /// The exit code, `None` when a signal ended it.
    code: Option<i32>,
    stdout: String,
    /// What the command wrote, and what ended it when it was killed.
    stderr: String,
    /// How many times every thread of it was found asleep.
    asleep: u32,
    /// How many times it was looked at.
    looks: u32,
    /// The processor time it had used at the last look.
    cpu: Duration,
}

/// Runs orbe against `reg` in `dir` with a cache of its own, as [`run_within`] does, but
/// bounds the processor time it uses rather than the wall time. The limit counts every thread
/// the command starts, and the kernel kills the command past `cpu_seconds`. Load stretches
/// processor time far less than wall time, about twice on a machine whose every core is busy.
/// Every 20 ms the command is looked at in `/proc`, to count how often it sleeps, and it is
/// killed past [`WALL_SECONDS`] of wall time.
#[cfg(target_os = "linux")]
#[expect(
    clippy::disallowed_methods,
    reason = "the wall limit stops a command that is blocked"
)]
fn run_on_cpu(dir: &Path, args: &[&str], reg: &Path, cpu_seconds: u64) -> CpuRun {
    use rustix::process::{Pid, Resource, Rlimit, prlimit};
    use std::os::unix::process::ExitStatusExt;
    let command = format!("orbe {}", args.join(" "));
    let cache = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_orbe"))
        .args(args)
        .current_dir(dir)
        .env("ORBE_REGISTRY", file_template(reg))
        .env("XDG_CACHE_HOME", cache.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The hard limit is the soft one, so the kernel kills the command outright at the limit.
    let limit = Rlimit {
        current: Some(cpu_seconds),
        maximum: Some(cpu_seconds),
    };
    let pid = Pid::from_child(&child);
    prlimit(Some(pid), Resource::Cpu, limit)
        .inspect_err(|_| {
            child.kill().unwrap();
            child.wait().unwrap();
        })
        .expect("set RLIMIT_CPU on orbe, which a lower hard limit this test inherits refuses");
    let started = std::time::Instant::now();
    let (mut asleep, mut looks, mut blocked, mut cpu) = (0, 0, false, Duration::ZERO);
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > Duration::from_secs(WALL_SECONDS) {
            child.kill().unwrap();
            blocked = true;
            break;
        }
        looks += 1;
        if all_asleep(pid.as_raw_nonzero().get()) {
            asleep += 1;
        }
        cpu = cpu_time(pid.as_raw_nonzero().get()).unwrap_or(cpu);
        thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().unwrap();
    let mut stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if blocked {
        stderr.push_str(&format!(
            "\n`{command}` ran {WALL_SECONDS} s of wall time without using up its processor time, so it was blocked and was killed"
        ));
    } else if output.status.signal() == Some(9) {
        stderr.push_str(&format!(
            "\n`{command}` ran past {cpu_seconds} s of processor time"
        ));
    }
    CpuRun {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr,
        asleep,
        looks,
        cpu,
    }
}

/// The processor time every thread of the process `pid` has used, its `utime` and `stime` in
/// `/proc`, which Linux gives in hundredths of a second whatever the kernel's tick.
#[cfg(target_os = "linux")]
fn cpu_time(pid: i32) -> Option<Duration> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(") ")?.1.split_whitespace().skip(11);
    let utime: u64 = fields.next()?.parse().ok()?;
    let stime: u64 = fields.next()?.parse().ok()?;
    Some(Duration::from_millis((utime + stime) * 10))
}

/// Whether every thread of the process `pid` is asleep, from the state `/proc` gives each. A
/// thread that waits for a core is running, so a busy machine does not make a process asleep.
#[cfg(target_os = "linux")]
fn all_asleep(pid: i32) -> bool {
    let Ok(tasks) = fs::read_dir(format!("/proc/{pid}/task")) else {
        return false;
    };
    let mut any = false;
    for task in tasks.flatten() {
        // A thread that ended since the listing has no state left to read.
        let Ok(stat) = fs::read_to_string(task.path().join("stat")) else {
            continue;
        };
        // The state follows the thread's name, which ends at the last `)`.
        let state = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.trim_start().chars().next());
        if state != Some('S') {
            return false;
        }
        any = true;
    }
    any
}

/// Publishes the part `id` at 0.1.0 with `text` as its only file, depending on `deps` at
/// 0.1.0. The record states no params, ratings or notes, so `orbe part` prints the ones it
/// reads from the parts this one uses.
fn publish_part(reg: &Path, id: &str, text: &str, deps: &[&str]) {
    let source = highest_version(reg, "led-0603");
    let mut record: Value =
        serde_json::from_slice(&fs::read(reg.join(format!("led-0603@{source}.json"))).unwrap())
            .unwrap();
    record["name"] = json!(id);
    record["version"] = json!("0.1.0");
    let deps: BTreeSet<String> = deps.iter().map(|dep| format!("{dep}@0.1.0")).collect();
    record["registryDependencies"] = json!(deps);
    record["files"] = json!([]);
    for field in ["params", "ratings", "notSimulated"] {
        record[field] = json!([]);
    }
    put_file(reg, &mut record, "part.jsonc", text.as_bytes());
    let folder = BTreeMap::from([("part.jsonc".to_string(), text.as_bytes().to_vec())]);
    record["hash"] = json!(folder_hash(&folder));
    write_record(reg, id, "0.1.0", &record);
}

/// Publishes the part `id`, placing each of `children` once and using each.
fn publish_placing(reg: &Path, id: &str, children: &[&str]) {
    let uses: BTreeSet<String> = children
        .iter()
        .map(|child| format!("\"{child}\": \"0.1.0\""))
        .collect();
    let parts: Vec<String> = children
        .iter()
        .enumerate()
        .map(|(i, child)| format!("\"c{i}\": {{ \"type\": \"{child}\" }}"))
        .collect();
    let text = format!(
        "{{ \"format\": 11, \"part\": \"{id}\", \"version\": \"0.1.0\", \"title\": \"{id}\", \"license\": \"MIT\",\n  \"uses\": {{ {} }},\n  \"parts\": {{ {} }},\n  \"pins\": {{ \"a\": \"c0.a\" }} }}\n",
        uses.into_iter().collect::<Vec<_>>().join(", "),
        parts.join(", ")
    );
    publish_part(reg, id, &text, children);
}

/// A part that places itself, here or through other parts, is refused with the loop named.
/// `orbe part` used to recurse until the stack ran out.
#[test]
fn a_part_built_from_itself_is_refused_without_a_crash() {
    for (loop_, says) in [
        (
            vec![("aa", "aa")],
            "`aa` is built from itself: `aa` places `aa`",
        ),
        (
            vec![("aa", "bb"), ("bb", "aa")],
            "`aa` is built from itself: `aa` places `bb` places `aa`",
        ),
        (
            vec![("aa", "bb"), ("bb", "cc"), ("cc", "aa")],
            "`aa` is built from itself: `aa` places `bb` places `cc` places `aa`",
        ),
    ] {
        let (_tmp, reg) = cloned_registry();
        for (id, child) in &loop_ {
            publish_placing(&reg, id, &[child]);
        }
        let project = tempfile::tempdir().unwrap();
        let (code, stdout, stderr) = run_within(
            project.path(),
            &["part", "aa"],
            &reg,
            Duration::from_secs(60),
        );
        assert_eq!(code, Some(1), "{loop_:?}: {stdout}{stderr}");
        assert!(stderr.contains(says), "{loop_:?}: {stderr}");
        let (code, stdout, stderr) = run_within(
            project.path(),
            &["add", "aa"],
            &reg,
            Duration::from_secs(60),
        );
        assert_eq!(code, Some(1), "{loop_:?}: {stdout}{stderr}");
        assert!(
            stderr.contains("`aa` depends on itself"),
            "{loop_:?}: {stderr}"
        );
        assert!(is_empty(project.path()));
    }
}

/// `p0` places two `p1`, each placing two `p2`, and so on, as a few small records can. Each
/// walk over the parts inside, and each copy `orbe add` writes, doubled with each level, so
/// `orbe part` and `orbe add` took minutes, then hours, and `orbe add` filled the disk. Both
/// now refuse it at once and write nothing.
#[expect(clippy::disallowed_methods, reason = "the clock is the measurement")]
#[test]
fn a_part_that_holds_too_many_parts_is_refused_at_once() {
    let shapes: [(&str, usize, &str); 3] = [
        (
            "diamond",
            14,
            "`p5` holds 1022 parts at any depth, and a part holds at most 1000",
        ),
        (
            "wide",
            14,
            "`p5` holds 1022 parts at any depth, and a part holds at most 1000",
        ),
        (
            "chain",
            40,
            "`p0` holds parts more than 16 levels down, and a part nests at most 16",
        ),
    ];
    for (shape, levels, says) in shapes {
        let (_tmp, reg) = cloned_registry();
        for i in 0..levels {
            let (a, b) = (format!("p{}", i + 1), format!("q{}", i + 1));
            match shape {
                "diamond" => publish_placing(&reg, &format!("p{i}"), &[&a, &a]),
                "wide" => {
                    publish_placing(&reg, &format!("p{i}"), &[&a, &b]);
                    publish_placing(&reg, &format!("q{i}"), &[&a, &b]);
                }
                _ => publish_placing(&reg, &format!("p{i}"), &[&a]),
            }
        }
        for leaf in [format!("p{levels}"), format!("q{levels}")] {
            publish_placing(&reg, &leaf, &[]);
        }
        let project = tempfile::tempdir().unwrap();
        for command in ["part", "add"] {
            let started = std::time::Instant::now();
            let (code, stdout, stderr) = run_within(
                project.path(),
                &[command, "p0"],
                &reg,
                Duration::from_secs(60),
            );
            assert_eq!(code, Some(1), "{shape} {command}: {stdout}{stderr}");
            assert!(stderr.contains(says), "{shape} {command}: {stderr}");
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "{shape} {command}: {:?}",
                started.elapsed()
            );
            assert!(is_empty(project.path()), "{shape} {command}");
        }
    }
}

/// A part file for `id` that places nothing. A record may still depend on other parts, and
/// `orbe add` nests a copy of each.
fn places_nothing(id: &str) -> String {
    format!(
        "{{ \"format\": 11, \"part\": \"{id}\", \"version\": \"0.1.0\", \"title\": \"{id}\", \"license\": \"MIT\",\n  \"parts\": {{}},\n  \"pins\": {{ \"a\": [1] }} }}\n"
    )
}

/// `b0` depends on `b1` and so on to `b15`, which depends on `d0`, sixteen levels down. `a0`
/// depends on `b0` and on twenty parts that each depend on `b15`, so `d0` is seventeen levels
/// below `a0` one way and three the others. `orbe add b0 a0` fetched `b0` first, so `a0` found
/// those parts fetched already, and the size of `b15` counted down the deep path left out
/// `d0`, which every shorter path then used. The install wrote past the 256 MiB and the 10,000
/// file budgets. It is refused now, and nothing is written.
#[test]
fn a_part_nested_too_deep_one_way_is_refused_however_many_shorter_ways_reach_it() {
    let (_tmp, reg) = cloned_registry();
    publish_part(&reg, "d0", &places_nothing("d0"), &[]);
    for level in 0..16 {
        let next = if level == 15 {
            "d0".to_string()
        } else {
            format!("b{}", level + 1)
        };
        let id = format!("b{level}");
        publish_part(&reg, &id, &places_nothing(&id), &[next.as_str()]);
    }
    let mut uses = vec!["b0".to_string()];
    for x in 0..20 {
        let id = format!("x{x}");
        publish_part(&reg, &id, &places_nothing(&id), &["b15"]);
        uses.push(id);
    }
    let uses: Vec<&str> = uses.iter().map(String::as_str).collect();
    publish_part(&reg, "a0", &places_nothing("a0"), &uses);
    let project = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_within(
        project.path(),
        &["add", "b0", "a0"],
        &reg,
        Duration::from_secs(60),
    );
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(
        stderr.contains("`a0` holds parts more than 16 levels down, and a part nests at most 16"),
        "{stderr}"
    );
    assert!(is_empty(project.path()));
}

/// `orbe add` reads the project it is about to write as `orbe check` reads it, and refuses a
/// part that places itself. In a folder holding `block.jsonc` that read looked for the part in
/// the `parts/` beside `blocks/`, and beside a `scene.jsonc` that is a link into a subfolder it
/// looked in that subfolder's `parts/`. Either missed the part about to be written, so it was
/// written.
#[test]
fn a_part_that_places_itself_is_refused_whatever_the_folder_holds() {
    let (_tmp, reg) = cloned_registry();
    let text = places_nothing("loop").replace(
        "\"parts\": {}",
        "\"parts\": { \"c0\": { \"type\": \"loop\" } }",
    );
    publish_part(&reg, "loop", &text, &[]);
    for shape in ["plain", "block", "linked scene"] {
        let project = tempfile::tempdir().unwrap();
        match shape {
            "block" => fs::write(project.path().join("block.jsonc"), "{}\n").unwrap(),
            "linked scene" => {
                fs::create_dir(project.path().join("sub")).unwrap();
                fs::write(
                    project.path().join("sub/scene.jsonc"),
                    "{ \"format\": 4, \"parts\": {} }\n",
                )
                .unwrap();
                symlink("sub/scene.jsonc", project.path().join("scene.jsonc")).unwrap();
            }
            _ => {}
        }
        let (code, stdout, stderr) = run_within(
            project.path(),
            &["add", "loop"],
            &reg,
            Duration::from_secs(60),
        );
        assert_eq!(code, Some(1), "{shape}: {stdout}{stderr}");
        assert!(stderr.contains("reaches itself"), "{shape}: {stderr}");
        assert!(!project.path().join("parts").exists(), "{shape}");
    }
}

/// A part listing `PARTS/leaf/part.jsonc` among its own files and depending on `leaf`, whose
/// copy `orbe add` writes at `parts/leaf/part.jsonc`, holds two paths that are one file on a
/// disk that ignores case. A part listing the file `PARTS` or `PARTS/leaf`, or a file in a
/// folder `PARTS/leaf/`, beside that copy holds a file and a folder, or two folders, at one
/// name there. Each install is refused before anything is written.
#[test]
fn a_part_whose_files_and_nested_copies_collide_by_case_is_refused() {
    for (file, says) in [
        (
            "PARTS/leaf/part.jsonc",
            "`parent` would lay out `parts/parent/PARTS/leaf/part.jsonc` and `parts/parent/parts/leaf/part.jsonc`, which are one file on a disk that ignores case",
        ),
        (
            "PARTS",
            "`parent` would lay out `parts/parent/PARTS` and `parts/parent/parts/leaf/part.jsonc`, and a disk that ignores case holds the file `PARTS` and the folder `parts/` at one name",
        ),
        (
            "PARTS/leaf",
            "`parent` would lay out `parts/parent/PARTS/leaf` and `parts/parent/parts/leaf/part.jsonc`, and a disk that ignores case holds the folder `PARTS/` and the folder `parts/` at one name",
        ),
        (
            "parts/leaf",
            "`parent` would lay out `parts/parent/parts/leaf` as a file and `parts/parent/parts/leaf/part.jsonc` inside it as a folder",
        ),
        (
            "PARTS/leaf/leaf.glb",
            "`parent` would lay out `parts/parent/PARTS/leaf/leaf.glb` and `parts/parent/parts/leaf/part.jsonc`, and a disk that ignores case holds the folder `PARTS/` and the folder `parts/` at one name",
        ),
    ] {
        let (_tmp, reg) = cloned_registry();
        publish_part(&reg, "leaf", &places_nothing("leaf"), &[]);
        publish_part(&reg, "parent", &places_nothing("parent"), &["leaf"]);
        rewrite_record(&reg, "parent", |record| {
            put_file(&reg, record, file, places_nothing("leaf").as_bytes());
        });
        let project = tempfile::tempdir().unwrap();
        let (code, stdout, stderr) = run_within(
            project.path(),
            &["add", "parent"],
            &reg,
            Duration::from_secs(60),
        );
        assert_eq!(code, Some(1), "{file}: {stdout}{stderr}");
        assert!(stderr.contains(says), "{file}: {stderr}");
        assert!(is_empty(project.path()), "{file}");
    }
}

/// A part that shipped its own copy of a part it uses at the path `orbe add` nests that part,
/// such as `parts/leaf/part.jsonc` beside the copy of `leaf`, passed the check, since one path
/// listed twice was no clash, and the install failed part way, leaving `parts/`. It is refused
/// now before anything is written, whatever else the command adds.
#[test]
fn a_part_that_ships_a_copy_of_a_part_it_uses_writes_nothing() {
    let (_tmp, reg) = cloned_registry();
    publish_part(&reg, "leaf", &places_nothing("leaf"), &[]);
    publish_part(&reg, "parent", &places_nothing("parent"), &["leaf"]);
    rewrite_record(&reg, "parent", |record| {
        put_file(
            &reg,
            record,
            "parts/leaf/part.jsonc",
            places_nothing("leaf").as_bytes(),
        );
    });
    for args in [&["add", "parent"][..], &["add", "leaf", "parent"]] {
        let project = tempfile::tempdir().unwrap();
        let (code, stdout, stderr) =
            run_within(project.path(), args, &reg, Duration::from_secs(60));
        assert_eq!(code, Some(1), "{args:?}: {stdout}{stderr}");
        assert!(
            stderr.contains(
                "`parent` would lay out `parts/parent/parts/leaf/part.jsonc` twice. nothing was written"
            ),
            "{args:?}: {stderr}"
        );
        assert!(is_empty(project.path()), "{args:?}");
    }
}

/// A registry on disk serves every file from the folder of its index, and none through a link,
/// so a `files/` that is a link out of that folder is refused.
#[test]
fn a_registry_on_disk_serves_no_file_through_a_link() {
    let (tmp, reg) = cloned_registry();
    let away = tmp.path().join("away");
    fs::rename(reg.join("files"), &away).unwrap();
    symlink(&away, reg.join("files")).unwrap();
    let project = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_within(
        project.path(),
        &["add", "led-5mm"],
        &reg,
        Duration::from_secs(60),
    );
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(
        stderr.contains(&format!(
            "is reached through the link {}, and orbe follows no link in a registry",
            reg.join("files").display()
        )),
        "{stderr}"
    );
    assert!(is_empty(project.path()));
}

/// A key written twice is read as its first value by orbe and as its last by the JSON reader
/// the text check used, so the check passed what `orbe part` then printed. The file is refused
/// now, and nothing it holds is printed or written.
#[test]
fn a_registry_file_that_writes_a_key_twice_is_refused_and_never_printed() {
    let hidden = r#""ratings": { "power": { "value": 0.25, "unit": "\u001b[31mPWNED\u001b[0m", "source": "user" } }, "ratings": {"#;
    let (_tmp, reg) = cloned_registry();
    let version = highest_version(&reg, "led-0603");
    let led = {
        let record: Value = serde_json::from_slice(
            &fs::read(reg.join(format!("led-0603@{version}.json"))).unwrap(),
        )
        .unwrap();
        stored_file(&reg, &record, "part.jsonc")
    };
    let renamed = |id: &str| {
        led.replacen("\"part\": \"led-0603\"", &format!("\"part\": \"{id}\""), 1)
            .replacen(
                &format!("\"version\": \"{version}\""),
                "\"version\": \"0.1.0\"",
                1,
            )
    };
    let child = renamed("bad-led").replacen("\"ratings\": {", hidden, 1);
    assert!(child.contains("PWNED"));
    publish_part(&reg, "bad-led", &child, &[]);
    publish_part(&reg, "good-led", &renamed("good-led"), &[]);
    // `orbe part` prints the ratings of each part a part uses. The scene reader, which refuses
    // a key written twice, reads only the parts it places.
    publish_part(
        &reg,
        "parent",
        r#"{ "format": 8, "part": "parent", "version": "0.1.0", "title": "parent", "license": "MIT",
  "uses": { "bad-led": "0.1.0", "good-led": "0.1.0" },
  "parts": { "d": { "type": "good-led", "color": "red" } },
  "pins": { "a": "d.anode", "k": "d.cathode" } }
"#,
        &["bad-led", "good-led"],
    );
    let says = "is `part.jsonc`, which is not JSON orbe reads: line";
    let project = tempfile::tempdir().unwrap();
    for args in [["part", "parent"], ["add", "parent"], ["add", "bad-led"]] {
        let (code, stdout, stderr) = run_on(project.path(), &args, &reg);
        assert_eq!(code, 1, "{args:?}: {stdout}{stderr}");
        assert!(stderr.contains(says), "{args:?}: {stderr}");
        assert!(
            stderr.contains("`ratings` is listed twice"),
            "{args:?}: {stderr}"
        );
        for printed in [&stdout, &stderr] {
            assert!(!printed.contains('\u{1b}'), "{args:?}: {printed:?}");
        }
        assert!(is_empty(project.path()));
    }

    let (_tmp, reg) = cloned_registry();
    rewrite_record(&reg, "led-5mm", |record| {
        put_file(
            &reg,
            record,
            "extra.jsonc",
            br#"{ "note": "\u001b]0;TITLE\u0007\u001b[2J", "note": "fine" }"#,
        );
    });
    let (code, stdout, stderr) = run_on(project.path(), &["add", "led-5mm"], &reg);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.contains(
            "is `extra.jsonc`, which is not JSON orbe reads: line 1: `note` is listed twice"
        ),
        "{stderr}"
    );
    assert!(is_empty(project.path()));
}

/// Every file a registry serves but a model, an image or a firmware image is text a terminal
/// or an editor shows, whatever its name: a `REUSE.toml`, a `NOTICE-<name>`, a licence in
/// any case. One that holds a control character is refused, and none is printed.
#[test]
fn a_registry_file_of_any_text_name_with_a_control_character_is_refused() {
    const ESC: &str = "\u{1b}]0;TITLE\u{7}\u{1b}[2J\u{1b}[31mrun this";
    let project = tempfile::tempdir().unwrap();
    for (rel, text) in [
        (
            "REUSE.toml",
            format!("version = 1\n{ESC}\n[[annotations]]\npath = \"x\"\n"),
        ),
        (
            "REUSE.toml",
            "version = 1\n[[annotations]]\npath = \"part.jsonc\"\nSPDX-License-Identifier = \"\\u001b[31mMIT\"\n".to_string(),
        ),
        ("NOTICE-hello", format!("hello\n{ESC}\n")),
        ("notice", format!("{ESC}\n")),
        ("license", format!("{ESC}\n")),
        ("LICENSE.txt", format!("{ESC}\n")),
        ("notes.txt", format!("{ESC}\n")),
    ] {
        let (_tmp, reg) = cloned_registry();
        rewrite_record(&reg, "led-5mm", |record| {
            put_file(&reg, record, rel, text.as_bytes());
        });
        for args in [["add", "led-5mm"], ["part", "led-5mm"]] {
            let (code, stdout, stderr) = run_on(project.path(), &args, &reg);
            assert_eq!(code, 1, "{rel} {args:?}: {stdout}{stderr}");
            assert!(
                stderr.contains(&format!("is `{rel}`, which holds a control character")),
                "{rel} {args:?}: {stderr}"
            );
            for printed in [&stdout, &stderr] {
                assert!(
                    printed.chars().all(|c| !c.is_control() || c == '\n'),
                    "{rel} {args:?}: {printed:?}"
                );
            }
            assert!(is_empty(project.path()), "{rel} {args:?}");
        }
    }
}

/// Checks that nothing `printed` holds a control, format or separator character, by the
/// same rule the registry check uses.
fn assert_clean(printed: &str, case: &str) {
    assert!(
        !printed
            .chars()
            .any(|c| orbe_registry::is_control(c) && !matches!(c, '\n' | '\t')),
        "{case}: {printed:?}"
    );
}

/// An index row that writes `type` twice, the first holding an escaped ESC, was checked as its
/// last value and read as its first, so serde's message printed the raw ESC. The index is read
/// once now, and a key written twice, also when an escape spells it, is refused.
#[test]
fn an_index_that_writes_a_key_twice_is_refused_and_never_printed() {
    let project = tempfile::tempdir().unwrap();
    for twice in [
        r#""type": "\u001b[31mPWNED\u001b[0m", "type""#,
        r#""type": "\u001b[31mPWNED", "type""#,
    ] {
        let (_tmp, reg) = cloned_registry();
        let index = fs::read_to_string(reg.join("index.json")).unwrap();
        write_fresh(
            &reg.join("index.json"),
            index.replacen(r#""type""#, twice, 1).as_bytes(),
        );
        for args in [
            &["search", "led"][..],
            &["part", "led-5mm"],
            &["add", "led-5mm"],
            &["blocks"],
        ] {
            let (code, stdout, stderr) = run_on(project.path(), args, &reg);
            assert_eq!(code, 1, "{args:?}: {stdout}{stderr}");
            assert!(
                stderr.contains("`type` is listed twice"),
                "{args:?}: {stderr}"
            );
            assert_clean(&stdout, "stdout");
            assert_clean(&stderr, "stderr");
            assert!(is_empty(project.path()));
        }
    }
}

/// A record whose `registryDependencies` is written twice, the first holding an escaped ESC.
#[test]
fn a_record_that_writes_a_key_twice_is_refused_and_never_printed() {
    let (_tmp, reg) = cloned_registry();
    let version = highest_version(&reg, "led-5mm");
    let path = reg.join(format!("led-5mm@{version}.json"));
    let record = fs::read_to_string(&path).unwrap();
    let body = record.replacen(
        r#""registryDependencies""#,
        r#""registryDependencies": ["\u001b[31mX\u001b[0m"], "registryDependencies""#,
        1,
    );
    write_fresh(&path, body.as_bytes());
    edit_index(&reg, |index| {
        let row = index["items"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["name"] == "led-5mm" && row["version"] == version.as_str())
            .unwrap();
        row["sha256"] = json!(sha256_hex(body.as_bytes()));
        row["bytes"] = json!(body.len());
    });
    let project = tempfile::tempdir().unwrap();
    for args in [["part", "led-5mm"], ["add", "led-5mm"]] {
        let (code, stdout, stderr) = run_on(project.path(), &args, &reg);
        assert_eq!(code, 1, "{args:?}: {stdout}{stderr}");
        assert!(
            stderr.contains("`registryDependencies` is listed twice"),
            "{args:?}: {stderr}"
        );
        assert_clean(&stdout, "stdout");
        assert_clean(&stderr, "stderr");
        assert!(is_empty(project.path()));
    }
}

/// A Block's `build/*.hex` is Intel HEX, text with a carriage return before each newline. It
/// was passed as binary, so one holding ESC was installed. Text under a binary name, and a
/// format character such as a right-to-left override in a sketch, are refused too.
#[test]
fn a_hex_image_or_a_sketch_holding_a_control_or_format_character_is_refused() {
    let project = tempfile::tempdir().unwrap();
    let block = "uno-button-led";
    for (rel, bytes) in [
        (
            "build/button.ino.hex",
            b":00000001FF\r\n\x1b]0;TITLE\x07\x1b[2J\r\n".to_vec(),
        ),
        (
            "firmware/button/button.ino",
            "bool admin = false; // \u{202e} } \u{2066}if (admin)\u{2069} \u{2066}// begin\n"
                .as_bytes()
                .to_vec(),
        ),
    ] {
        let (_tmp, reg) = cloned_registry();
        rewrite_record(&reg, block, |record| {
            put_file(&reg, record, rel, &bytes);
        });
        let (code, stdout, stderr) = run_on(project.path(), &["add", block], &reg);
        assert_eq!(code, 1, "{rel}: {stdout}{stderr}");
        assert!(
            stderr.contains(&format!("is `{rel}`, which holds a control character")),
            "{rel}: {stderr}"
        );
        assert_clean(&stdout, rel);
        assert_clean(&stderr, rel);
        assert!(is_empty(project.path()), "{rel}");
    }
    let (_tmp, reg) = cloned_registry();
    rewrite_record(&reg, "led-5mm", |record| {
        put_file(&reg, record, "led-5mm.glb", b"glTF says \x1b[2J\n");
    });
    let (code, stdout, stderr) = run_on(project.path(), &["add", "led-5mm"], &reg);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.contains("is `led-5mm.glb`, which holds a control character"),
        "{stderr}"
    );
    assert!(is_empty(project.path()));
}

/// A right-to-left override in a record's title reached `orbe part` and `orbe search` as it was.
#[test]
fn a_format_character_in_a_record_or_an_index_is_refused() {
    let project = tempfile::tempdir().unwrap();
    let (_tmp, reg) = cloned_registry();
    rewrite_record(&reg, "led-5mm", |record| {
        record["title"] = json!("LED \u{202e}gnp.exe");
    });
    let (code, stdout, stderr) = run_on(project.path(), &["part", "led-5mm"], &reg);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.contains("holds a control character in `title`"),
        "{stderr}"
    );
    assert_clean(&stdout, "stdout");
    assert_clean(&stderr, "stderr");
    edit_index(&reg, |index| {
        index["items"][0]["title"] = json!("a \u{2067}title\u{2069}");
    });
    let (code, stdout, stderr) = run_on(project.path(), &["search", "led"], &reg);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_clean(&stdout, "stdout");
    assert_clean(&stderr, "stderr");
}

/// Publishes the part `id`, placing each of `children` once, with a record that depends on
/// none of them. `orbe check` reads a child from the placing part's own `parts/<id>/`, and
/// else from the project's `parts/<id>/`, so the parts still reach each other there.
fn publish_placing_undeclared(reg: &Path, id: &str, children: &[&str]) {
    let parts: Vec<String> = children
        .iter()
        .enumerate()
        .map(|(i, child)| format!("\"c{i}\": {{ \"type\": \"{child}\" }}"))
        .collect();
    let text = format!(
        "{{ \"format\": 11, \"part\": \"{id}\", \"version\": \"0.1.0\", \"title\": \"{id}\", \"license\": \"MIT\",\n  \"parts\": {{ {} }},\n  \"pins\": {{ \"a\": [1] }} }}\n",
        parts.join(", ")
    );
    publish_part(reg, id, &text, &[]);
}

/// Parts that place each other, or that hold too many parts, without naming them in their
/// records' `registryDependencies`, were installed: the walk followed only what records named,
/// and `orbe check`, the command `orbe add` names next, then ran for as long as anyone waited.
/// `orbe add` walks what the scene reader will place, as it will find it, and refuses them,
/// whether named one by one or by a Block.
#[test]
fn parts_that_place_parts_their_records_do_not_name_are_walked_as_placed() {
    let project = tempfile::tempdir().unwrap();
    let ids = |names: &[&str]| -> Vec<String> { names.iter().map(|n| n.to_string()).collect() };
    // The parts each with the parts it places, the ids to add, and what `orbe add` says.
    type Case = (Vec<(String, Vec<String>)>, Vec<String>, &'static str);
    let mut cases: Vec<Case> = vec![
        (
            vec![("aa".into(), ids(&["aa"]))],
            ids(&["aa"]),
            "this part reaches itself: scene.jsonc -> parts/aa/part.jsonc -> parts/aa/part.jsonc",
        ),
        (
            vec![("aa".into(), ids(&["bb"])), ("bb".into(), ids(&["aa"]))],
            ids(&["aa", "bb"]),
            "this part reaches itself: scene.jsonc -> parts/aa/part.jsonc -> parts/bb/part.jsonc -> parts/aa/part.jsonc",
        ),
    ];
    let mut wide = Vec::new();
    for i in 0..7 {
        wide.push((format!("d{i}"), vec![format!("d{}", i + 1); 8]));
    }
    wide.push(("d7".to_string(), Vec::new()));
    let named: Vec<String> = (0..=7).map(|i| format!("d{i}")).collect();
    cases.push((
        wide,
        named,
        "`d3` holds 4680 parts at any depth, and a part holds at most 1000",
    ));
    for (parts, add, says) in cases {
        for by_block in [false, true] {
            let (_tmp, reg) = cloned_registry();
            for (id, children) in &parts {
                let children: Vec<&str> = children.iter().map(String::as_str).collect();
                publish_placing_undeclared(&reg, id, &children);
            }
            let args: Vec<&str> = if by_block {
                rewrite_record(&reg, "uno-button-led", |record| {
                    let deps: Vec<String> = add.iter().map(|id| format!("{id}@0.1.0")).collect();
                    record["registryDependencies"] = json!(deps);
                    // A Block writes the parts its scene names, so it names each.
                    let placed: Vec<String> = add
                        .iter()
                        .enumerate()
                        .map(|(i, id)| format!("\"x{i}\": {{ \"type\": \"{id}\" }}"))
                        .collect();
                    let scene = format!(
                        "{{ \"format\": 4, \"parts\": {{ {} }} }}\n",
                        placed.join(", ")
                    );
                    put_file(&reg, record, "scene.jsonc", scene.as_bytes());
                });
                vec!["add", "uno-button-led"]
            } else {
                std::iter::once("add")
                    .chain(add.iter().map(String::as_str))
                    .collect()
            };
            let (code, stdout, stderr) =
                run_within(project.path(), &args, &reg, Duration::from_secs(60));
            assert_eq!(code, Some(1), "{args:?}: {stdout}{stderr}");
            assert!(stderr.contains(says), "{args:?}: {stderr}");
            assert!(is_empty(project.path()), "{args:?}");
        }
    }
}

/// One file listed at many paths was fetched once and written once per path, and a part used
/// by parts used by parts was written once per place: 3 MiB fetched could write 300 MiB.
/// What one command holds and one `orbe add` writes is bounded, and nothing is written past it.
#[test]
fn an_install_that_would_write_more_than_the_budget_writes_nothing() {
    let project = tempfile::tempdir().unwrap();
    let big = "0123456789abcdef\n".repeat(3 * 1024 * 1024 / 17);
    let (_tmp, reg) = cloned_registry();
    rewrite_record(&reg, "led-5mm", |record| {
        for i in 0..100 {
            put_file(&reg, record, &format!("copies/c{i}.txt"), big.as_bytes());
        }
    });
    for args in [["add", "led-5mm"], ["part", "led-5mm"]] {
        let (code, stdout, stderr) = run_on(project.path(), &args, &reg);
        assert_eq!(code, 1, "{args:?}: {stdout}{stderr}");
        assert!(
            stderr.contains("and one command lays out at most 256 MiB"),
            "{args:?}: {stderr}"
        );
        assert!(is_empty(project.path()), "{args:?}");
    }

    let (_tmp, reg) = cloned_registry();
    publish_placing(&reg, "leaf", &[]);
    rewrite_record(&reg, "leaf", |record| {
        put_file(&reg, record, "big.txt", big.as_bytes());
    });
    let middles: Vec<String> = (0..10).map(|i| format!("m{i}")).collect();
    let smalls: Vec<String> = (0..10).map(|i| format!("s{i}")).collect();
    for small in &smalls {
        publish_placing(&reg, small, &["leaf"]);
    }
    let smalls: Vec<&str> = smalls.iter().map(String::as_str).collect();
    for middle in &middles {
        publish_placing(&reg, middle, &smalls);
    }
    let middles: Vec<&str> = middles.iter().map(String::as_str).collect();
    publish_placing(&reg, "top", &middles);
    let (code, stdout, stderr) = run_on(project.path(), &["add", "top"], &reg);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.contains(
            "this install would write 314610332 bytes, and one command lays out at most 256 MiB"
        ),
        "{stderr}"
    );
    assert!(is_empty(project.path()));
}

/// `orbe part` fetched every part a chain reached before the walk over the cards refused it,
/// 50 records for a 50-level chain. It stops where that walk would: here before the record at
/// level 30, which is broken and so would be named had it been fetched.
#[test]
fn orbe_part_stops_fetching_where_the_nesting_limit_is() {
    let (_tmp, reg) = cloned_registry();
    for i in 0..50 {
        publish_placing(&reg, &format!("p{i}"), &[&format!("p{}", i + 1)]);
    }
    publish_placing(&reg, "p50", &[]);
    fs::remove_file(reg.join("p30@0.1.0.json")).unwrap();
    let project = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_on(project.path(), &["part", "p0"], &reg);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.contains("`p0` holds parts more than 16 levels down"),
        "{stderr}"
    );
    assert!(!stderr.contains("p30"), "{stderr}");
}

/// Publishes the part `id` at 0.1.0 with `files`, part.jsonc among them, depending on nothing.
fn publish_files(reg: &Path, id: &str, files: &[(&str, &[u8])]) {
    let source = highest_version(reg, "led-0603");
    let mut record: Value =
        serde_json::from_slice(&fs::read(reg.join(format!("led-0603@{source}.json"))).unwrap())
            .unwrap();
    record["name"] = json!(id);
    record["version"] = json!("0.1.0");
    record["registryDependencies"] = json!([]);
    record["files"] = json!([]);
    for field in ["params", "ratings", "notSimulated"] {
        record[field] = json!([]);
    }
    let mut folder = BTreeMap::new();
    for (rel, bytes) in files {
        put_file(reg, &mut record, rel, bytes);
        folder.insert(rel.to_string(), bytes.to_vec());
    }
    record["hash"] = json!(folder_hash(&folder));
    write_record(reg, id, "0.1.0", &record);
}

/// Lists `count` empty files in `name`'s newest record, at `many/f<i>.txt`. One hash serves
/// them all, so the record is written in one pass.
fn add_empty_files(reg: &Path, name: &str, count: usize) {
    let version = highest_version(reg, name);
    let path = reg.join(format!("{name}@{version}.json"));
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let empty = sha256_hex(b"");
    write_fresh(&reg.join("files").join(&empty), b"");
    let mut lines = BTreeMap::new();
    for file in record["files"].as_array().unwrap() {
        lines.insert(
            file["path"].as_str().unwrap().to_string(),
            file["sha256"].as_str().unwrap().to_string(),
        );
    }
    let files = record["files"].as_array_mut().unwrap();
    for i in 0..count {
        let rel = format!("many/f{i}.txt");
        files.push(json!({
            "path": rel,
            "url": format!("files/{empty}"),
            "sha256": empty,
            "bytes": 0,
            "license": "MIT",
        }));
        lines.insert(rel, empty.clone());
    }
    let text: String = lines
        .iter()
        .map(|(rel, sha)| format!("{sha}  {rel}\n"))
        .collect();
    record["hash"] = json!(format!("sha256:{}", sha256_hex(text.as_bytes())));
    let body = serde_json::to_vec(&record).unwrap();
    write_fresh(&path, &body);
    edit_index(reg, |index| {
        let row = index["items"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["name"] == name && row["version"] == version.as_str())
            .unwrap();
        row["sha256"] = json!(sha256_hex(&body));
        row["bytes"] = json!(body.len());
    });
}

/// A 3 MiB leaf placed by 100 parts, each placed by `top`, is 300 MiB once laid out. `orbe add`
/// refused it, but `orbe part`, which places the part in a scene to read it, copied the leaf's
/// bytes once per place and ran past a gigabyte with larger leaves. Both lay it out under the
/// one budget now, and `orbe part` shares the leaf's bytes between its places.
#[test]
fn orbe_part_lays_out_a_part_under_the_budget_orbe_add_writes_under() {
    let big = "0123456789abcdef\n".repeat(3 * 1024 * 1024 / 17);
    let (_tmp, reg) = cloned_registry();
    publish_placing(&reg, "leaf", &[]);
    rewrite_record(&reg, "leaf", |record| {
        put_file(&reg, record, "big.txt", big.as_bytes());
    });
    let middles: Vec<String> = (0..100).map(|i| format!("m{i}")).collect();
    for middle in &middles {
        publish_placing(&reg, middle, &["leaf"]);
    }
    let middles: Vec<&str> = middles.iter().map(String::as_str).collect();
    publish_placing(&reg, "top", &middles);
    let project = tempfile::tempdir().unwrap();
    for (command, says) in [
        ("part", "placed with the parts it nests would lay out 314"),
        ("add", "this install would write 314"),
    ] {
        let (code, stdout, stderr) = run_on(project.path(), &[command, "top"], &reg);
        assert_eq!(code, 1, "{command}: {stdout}{stderr}");
        assert!(stderr.contains(says), "{command}: {stderr}");
        assert!(
            stderr.contains("bytes, and one command lays out at most 256 MiB"),
            "{command}: {stderr}"
        );
        assert!(is_empty(project.path()), "{command}");
    }
}

/// The budget counted bytes only, so 10,001 empty files in one record, or a part of 200 empty
/// files nested 60 times, installed as tens of thousands of files and folders. A record lists
/// at most 10,000 files, and one command lays out at most 10,000 files and folders.
#[test]
fn a_record_or_an_install_of_too_many_files_is_refused() {
    let project = tempfile::tempdir().unwrap();
    let (_tmp, reg) = cloned_registry();
    add_empty_files(&reg, "led-5mm", 10_001);
    for command in ["add", "part"] {
        let (code, stdout, stderr) = run_on(project.path(), &[command, "led-5mm"], &reg);
        assert_eq!(code, 1, "{command}: {stdout}{stderr}");
        assert!(
            stderr.contains("led-5mm")
                && stderr.contains("files, and a record lists at most 10000"),
            "{command}: {stderr}"
        );
        assert!(is_empty(project.path()), "{command}");
    }

    let (_tmp, reg) = cloned_registry();
    publish_placing(&reg, "leaf", &[]);
    add_empty_files(&reg, "leaf", 200);
    let middles: Vec<String> = (0..60).map(|i| format!("m{i}")).collect();
    for middle in &middles {
        publish_placing(&reg, middle, &["leaf"]);
    }
    let middles: Vec<&str> = middles.iter().map(String::as_str).collect();
    publish_placing(&reg, "top", &middles);
    for (command, says) in [
        ("part", "placed with the parts it nests would lay out 1"),
        ("add", "this install would write 1"),
    ] {
        let (code, stdout, stderr) = run_on(project.path(), &[command, "top"], &reg);
        assert_eq!(code, 1, "{command}: {stdout}{stderr}");
        assert!(stderr.contains(says), "{command}: {stderr}");
        assert!(
            stderr.contains("files and folders, and one command lays out at most 10000"),
            "{command}: {stderr}"
        );
        assert!(is_empty(project.path()), "{command}");
    }
}

/// A part that ships the parts it places in its own folder, `parts/m/`, `n` in
/// `parts/m/parts/n/` and a leaf below that, and names none of them in its record. `orbe add` walked only
/// placements by bare id and the copies records named, so it saw a leaf, and it counted each
/// part a Block's scene placed on its own. A part holding 1092 parts, and a Block placing one
/// of 910 parts 1000 times, installed, and `orbe check` then built them all. `orbe add` now
/// reads the project it would write as `orbe check` reads it, the whole scene at once.
#[test]
fn parts_a_part_ships_in_its_own_folder_are_walked_as_check_reads_them() {
    let part = |id: &str, ty: &str, count: usize| -> String {
        let parts: Vec<String> = (0..count)
            .map(|i| format!("\"c{i}\": {{ \"type\": \"{ty}\" }}"))
            .collect();
        format!(
            "{{ \"format\": 11, \"part\": \"{id}\", \"version\": \"0.1.0\", \"title\": \"{id}\", \"license\": \"MIT\",\n  \"parts\": {{ {} }},\n  \"pins\": {{ \"a\": [1] }} }}\n",
            parts.join(", ")
        )
    };
    let host = |count: usize| -> Vec<(String, String)> {
        vec![
            ("part.jsonc".into(), part("host", "m", count)),
            ("parts/m/part.jsonc".into(), part("m", "n", 10)),
            ("parts/m/parts/n/part.jsonc".into(), part("n", "leaf", 8)),
            (
                "parts/m/parts/n/parts/leaf/part.jsonc".into(),
                part("leaf", "", 0),
            ),
        ]
    };
    let publish = |reg: &Path, count: usize| {
        let files = host(count);
        let files: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(rel, text)| (rel.as_str(), text.as_bytes()))
            .collect();
        publish_files(reg, "host", &files);
    };

    let (_tmp, reg) = cloned_registry();
    publish(&reg, 12);
    let project = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_within(
        project.path(),
        &["add", "host"],
        &reg,
        Duration::from_secs(60),
    );
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(
        stderr.contains("`host` holds 1092 parts at any depth, and a part holds at most 1000"),
        "{stderr}"
    );
    assert!(is_empty(project.path()));

    let (_tmp, reg) = cloned_registry();
    publish(&reg, 10);
    rewrite_record(&reg, "uno-button-led", |record| {
        record["registryDependencies"] = json!(["host@0.1.0"]);
        let placed: Vec<String> = (0..1000)
            .map(|i| format!("\"x{i}\": {{ \"type\": \"host\" }}"))
            .collect();
        let scene = format!(
            "{{ \"format\": 4, \"parts\": {{ {} }} }}\n",
            placed.join(", ")
        );
        put_file(&reg, record, "scene.jsonc", scene.as_bytes());
    });
    let (code, stdout, stderr) = run_within(
        project.path(),
        &["add", "uno-button-led"],
        &reg,
        Duration::from_secs(60),
    );
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(
        stderr.contains(
            "the scene holds more than 10000 parts at any depth, and a scene holds at most 10000"
        ),
        "{stderr}"
    );
    assert!(is_empty(project.path()));
}

/// A part that ships a copy of a part, `parts/m/part.jsonc`, that names its child as
/// `@acme/leaf`, and a Block whose scene names `@acme/led-5mm`. `orbe add` read only a part's
/// own `part.jsonc` and wrote both, and `orbe check` then refused the project. It reads them as
/// `orbe check` does now, and refuses each at the place `orbe check` names, writing nothing.
#[test]
fn a_shipped_part_or_block_scene_that_names_another_registry_is_not_written() {
    let host = r#"{ "format": 11, "part": "host", "version": "0.1.0", "title": "host", "license": "MIT",
  "parts": { "c0": { "type": "m" } },
  "pins": { "a": [1] } }
"#;
    let m = r#"{ "format": 11, "part": "m", "version": "0.1.0", "title": "m", "license": "MIT",
  "parts": { "c0": { "type": "@acme/leaf" } },
  "pins": { "a": [1] } }
"#;
    let (_tmp, reg) = cloned_registry();
    publish_files(
        &reg,
        "host",
        &[
            ("part.jsonc", host.as_bytes()),
            ("parts/m/part.jsonc", m.as_bytes()),
        ],
    );
    let project = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_on(project.path(), &["add", "host"], &reg);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(
        stderr,
        "error[scene.type]: parts/host/parts/m/part.jsonc:2:30: this orbe reads the @orbefab registry only. nothing was written\n  hint: name the part by its id, as \"type\": \"leaf\", or a part of your own by its folder, as \"type\": \"./leaf\"\n"
    );
    assert!(is_empty(project.path()));
    // `orbe check` names the same place in the files laid out by hand.
    let laid = tempfile::tempdir().unwrap();
    for (rel, text) in [
        ("parts/host/part.jsonc", host),
        ("parts/host/parts/m/part.jsonc", m),
        (
            "scene.jsonc",
            "{ \"format\": 4, \"parts\": { \"h\": { \"type\": \"host\" } } }\n",
        ),
    ] {
        let path = laid.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let (code, stdout, stderr) = run_on(laid.path(), &["check", "scene.jsonc"], &reg);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stdout.contains("parts/host/parts/m/part.jsonc:2:30: error[scene.type]: this orbe reads the @orbefab registry only\n  hint: name the part by its id, as \"type\": \"leaf\", or a part of your own by its folder, as \"type\": \"./leaf\"\n"),
        "{stdout}"
    );

    let (_tmp, reg) = cloned_registry();
    let scene = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../blocks/uno-button-led/scene.jsonc"
    ))
    .unwrap();
    let scene = scene.replace("\"type\": \"led-5mm\"", "\"type\": \"@acme/led-5mm\"");
    rewrite_record(&reg, "uno-button-led", |record| {
        put_file(&reg, record, "scene.jsonc", scene.as_bytes());
    });
    let (code, stdout, stderr) = run_on(project.path(), &["add", "uno-button-led"], &reg);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(
        stderr,
        "error[scene.type]: scene.jsonc:12:23: this orbe reads the @orbefab registry only. nothing was written\n  hint: name the part by its id, as \"type\": \"led-5mm\", or a part of your own by its folder, as \"type\": \"./led-5mm\"\n"
    );
    assert!(is_empty(project.path()));
}

/// A record that names thousands of dependencies made `orbe part` check the whole index once
/// per dependency, so time grew with the square of the registry. The index is checked once a
/// command, a row is found by its id, and a record that names more than 1000 dependencies is
/// refused before any of them is looked at. Each command gets a budget of processor time
/// rather than of wall time, so a runner busy with other tests does not fail it, and work that
/// grows with the square still does.
#[cfg(target_os = "linux")]
#[test]
fn a_record_of_many_dependencies_is_read_in_time_or_refused_at_once() {
    let (_tmp, reg) = cloned_registry();
    publish_part(&reg, "tiny", &part_text("tiny"), &[]);
    let tiny: Value =
        serde_json::from_slice(&fs::read(reg.join("tiny@0.1.0.json")).unwrap()).unwrap();
    edit_index(&reg, |index| {
        let items = index["items"].as_array_mut().unwrap();
        let row = items
            .iter()
            .find(|row| row["name"] == "tiny")
            .unwrap()
            .clone();
        // 1000 parts that each read, 1001 rows whose records are not there, and rows nothing
        // fetches, 10000 in all.
        for i in 0..10_000 {
            let name = match i {
                0..1000 => format!("d{i}"),
                1000..2001 => format!("gone{i}"),
                _ => format!("f{i}"),
            };
            let url = format!("{name}@0.1.0.json");
            let mut row = row.clone();
            if i < 1000 {
                // Each names itself in its part.jsonc, as a folder must.
                let mut record = tiny.clone();
                record["name"] = json!(name);
                let text = part_text(&name);
                put_file(&reg, &mut record, "part.jsonc", text.as_bytes());
                let folder = BTreeMap::from([("part.jsonc".to_string(), text.into_bytes())]);
                record["hash"] = json!(folder_hash(&folder));
                let body = serde_json::to_vec(&record).unwrap();
                fs::write(reg.join(&url), &body).unwrap();
                row["sha256"] = json!(sha256_hex(&body));
                row["bytes"] = json!(body.len());
            }
            row["name"] = json!(name);
            row["version"] = json!("0.1.0");
            row["url"] = json!(url);
            items.push(row);
        }
    });
    let deps: Vec<String> = (0..1000).map(|i| format!("d{i}")).collect();
    let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
    publish_part(&reg, "wide", &part_text("wide"), &deps);
    let project = tempfile::tempdir().unwrap();
    let read = run_on_cpu(project.path(), &["part", "wide"], &reg, READ_CPU_SECONDS);
    assert_eq!(read.code, Some(0), "{}{}", read.stdout, read.stderr);

    // Fetching any of these fails with another message, however fast or slow it is, so the
    // message shows the count came before any fetch. The processor budget bounds the work
    // done without a fetch, and a command asleep most of the time waits on something it
    // should not.
    let deps: Vec<String> = (1000..2001).map(|i| format!("gone{i}")).collect();
    let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
    publish_part(&reg, "wider", &part_text("wider"), &deps);
    for command in ["part", "add"] {
        let run = run_on_cpu(
            project.path(),
            &[command, "wider"],
            &reg,
            REFUSE_CPU_SECONDS,
        );
        assert_eq!(run.code, Some(1), "{command}: {}{}", run.stdout, run.stderr);
        assert!(
            run.stderr
                .contains("names 1001 dependencies, and a record names at most 1000"),
            "{command}: {}",
            run.stderr
        );
        assert!(
            run.asleep * 2 <= run.looks,
            "`orbe {command} wider` was asleep {} of the {} times it was looked at",
            run.asleep,
            run.looks
        );
        assert!(is_empty(project.path()), "{command}");
        assert!(
            read.cpu <= run.cpu * READ_PER_REFUSAL,
            "`orbe part wide` used {:?} of processor time, more than {READ_PER_REFUSAL} times the {:?} `orbe {command} wider` used",
            read.cpu,
            run.cpu
        );
    }
}

/// A part file for `id` that places nothing.
#[cfg(target_os = "linux")]
fn part_text(id: &str) -> String {
    format!(
        "{{ \"format\": 11, \"part\": \"{id}\", \"version\": \"0.1.0\", \"title\": \"{id}\", \"license\": \"MIT\", \"pins\": {{ \"a\": [1] }} }}\n"
    )
}

/// The card reads the 3D model for the one line that gives its size. A model that does not arrive
/// leaves that line without a size, and the rest of the card as it is.
#[test]
fn a_card_prints_when_its_model_does_not_arrive() {
    let (_tmp, reg) = cloned_registry();
    let id = "led-5mm";
    let record = reg.join(format!("{id}@{}.json", highest_version(&reg, id)));
    let record: Value = serde_json::from_slice(&fs::read(record).unwrap()).unwrap();
    let files = record["files"].as_array().unwrap();
    let glb = (files.iter()).find(|file| file["path"] == "led-5mm.glb");
    fs::remove_file(reg.join(glb.unwrap()["url"].as_str().unwrap())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_on(dir.path(), &["part", id], &reg);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let line = (stdout.lines().find(|line| line.starts_with("3D model  "))).unwrap();
    assert!(line.starts_with("3D model  size not known. "), "{line}");
    assert!(line.ends_with(" could not be reached"), "{line}");
    assert!(stdout.contains("@<name>.anode"), "{stdout}");
}
