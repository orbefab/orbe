//! The anonymous count on requests to the official registry, end to end. A local proxy stands
//! in for orbefab.com, with a certificate the test makes, and serves the registry built from
//! this commit, so nothing here leaves the machine. curl reaches it through `https_proxy`. It
//! also stands in for other.example, a host that is not the registry, and answers a request
//! with a redirect when a test asks it to.

use crate::registry_env;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread;
use std::time::Duration;

const NOTICE: &str = "note: orbe counts installs anonymously, with no ID and no IP. \
                      DO_NOT_TRACK=1 or ORBE_NO_COUNT=1 turns it off. \
                      https://orbefab.com/orbe/#privacy\n";

/// Every variable the count reads, so the machine running the test changes nothing.
const READ: [&str; 22] = [
    "CI",
    "GITHUB_ACTIONS",
    "TF_BUILD",
    "BUILD_ID",
    "BUILD_BUILDID",
    "TEAMCITY_VERSION",
    "CODEBUILD_BUILD_ID",
    "AI_AGENT",
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CODEX_SANDBOX",
    "CODEX_THREAD_ID",
    "GEMINI_CLI",
    "CURSOR_AGENT",
    "COPILOT_CLI",
    "OPENCODE",
    "DO_NOT_TRACK",
    "ORBE_NO_COUNT",
    "ORBE_REGISTRY",
    "NO_PROXY",
    "no_proxy",
    "ALL_PROXY",
];

const PROXY_PY: &str = r#"
import os
import socket
import ssl
import sys
import threading
from urllib.parse import unquote

port_file, cert, key, root, log, moves = sys.argv[1:7]
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(cert, key)
lock = threading.Lock()

def head(reader):
    lines = []
    while True:
        line = reader.readline()
        if not line or line in (b"\r\n", b"\n"):
            return lines
        lines.append(line.rstrip(b"\r\n").decode("latin-1"))

def moved(host, path):
    try:
        with open(moves, encoding="utf-8") as handle:
            for line in handle:
                words = line.split()
                if len(words) == 3 and words[0] == host and words[1] == path:
                    return words[2]
    except OSError:
        pass
    return None

def serve(conn):
    try:
        connect = head(conn.makefile("rb"))
        hosts = ("orbefab.com", "other.example")
        target = connect[0].split(" ") if connect else []
        host = target[1].rsplit(":", 1)[0] if len(target) > 1 else ""
        if target[:1] != ["CONNECT"] or host not in hosts or not target[1].endswith(":443"):
            conn.sendall(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            return
        conn.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")
        tls = context.wrap_socket(conn, server_side=True)
        reader = tls.makefile("rb")
        while True:
            request = head(reader)
            if not request:
                return
            with lock:
                with open(log, "a", encoding="utf-8") as handle:
                    handle.write("\n".join(request) + "\n\n")
            path = request[0].split(" ")[1]
            location = moved(host, path)
            if location:
                tls.sendall(b"HTTP/1.1 302 Found\r\nLocation: " + location.encode() + b"\r\nContent-Length: 0\r\n\r\n")
                continue
            path = path.split("?")[0]
            rel = unquote(path[len("/orbe/r/"):]) if path.startswith("/orbe/r/") else ""
            body, status = b"no", b"404 Not Found"
            if rel and ".." not in rel.split("/"):
                try:
                    with open(os.path.join(root, rel), "rb") as handle:
                        body, status = handle.read(), b"200 OK"
                except OSError:
                    pass
            tls.sendall(b"HTTP/1.1 " + status + b"\r\nContent-Length: " + str(len(body)).encode() + b"\r\n\r\n" + body)
    except Exception:
        pass
    finally:
        conn.close()

server = socket.socket()
server.bind(("127.0.0.1", 0))
server.listen(64)
with open(port_file, "w", encoding="utf-8") as handle:
    handle.write(str(server.getsockname()[1]))
while True:
    conn, _ = server.accept()
    threading.Thread(target=serve, args=(conn,), daemon=True).start()
"#;

struct Proxy {
    port: u16,
    cert: PathBuf,
    log: PathBuf,
    child: Child,
    dir: tempfile::TempDir,
}

impl Proxy {
    fn start() -> Proxy {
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
                "/CN=orbefab.com",
                "-addext",
                "subjectAltName=DNS:orbefab.com,DNS:other.example",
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
        let script = dir.path().join("proxy.py");
        fs::write(&script, PROXY_PY).unwrap();
        let port_file = dir.path().join("port");
        let log = dir.path().join("requests");
        let out = File::create(dir.path().join("out")).unwrap();
        let child = Command::new("python3")
            .arg(&script)
            .arg(&port_file)
            .arg(&cert)
            .arg(&key)
            .arg(registry_env::dir())
            .arg(&log)
            .arg(dir.path().join("moves"))
            .stdout(out.try_clone().unwrap())
            .stderr(out)
            .spawn()
            .unwrap();
        let mut port = 0;
        for _ in 0..100 {
            if let Ok(text) = fs::read_to_string(&port_file)
                && let Ok(read) = text.trim().parse()
            {
                port = read;
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert_ne!(
            port,
            0,
            "the proxy wrote no port: {}",
            fs::read_to_string(dir.path().join("out")).unwrap_or_default()
        );
        Proxy {
            port,
            cert,
            log,
            child,
            dir,
        }
    }

    /// From now on `host` answers a GET of `path` with a 302 to `location`.
    fn redirect(&self, host: &str, path: &str, location: &str) {
        fs::write(
            self.dir.path().join("moves"),
            format!("{host} {path} {location}\n"),
        )
        .unwrap();
    }

    /// Each request the proxy saw since the last call, as its request line and headers.
    fn take(&self) -> Vec<Vec<String>> {
        let text = fs::read_to_string(&self.log).unwrap_or_default();
        let _ = fs::remove_file(&self.log);
        text.split("\n\n")
            .filter(|block| !block.trim().is_empty())
            .map(|block| block.lines().map(str::to_string).collect())
            .collect()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Run {
    ok: bool,
    stderr: String,
}

/// Runs orbe with `home` as its home and config folder, through the proxy, with `env` set.
fn orbe(proxy: &Proxy, home: &Path, args: &[&str], env: &[(&str, &str)]) -> Run {
    let mut command = Command::new(env!("CARGO_BIN_EXE_orbe"));
    command.args(args).current_dir(proxy.dir.path());
    for key in READ {
        command.env_remove(key);
    }
    let address = format!("http://127.0.0.1:{}", proxy.port);
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("https_proxy", &address)
        .env("HTTPS_PROXY", &address)
        .env("CURL_CA_BUNDLE", &proxy.cert)
        .env("SSL_CERT_FILE", &proxy.cert);
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.output().unwrap();
    Run {
        ok: output.status.success(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

fn header<'a>(request: &'a [String], name: &str) -> Option<&'a str> {
    let prefix = format!("{}: ", name.to_ascii_lowercase());
    request
        .iter()
        .find(|line| line.to_ascii_lowercase().starts_with(&prefix))
        .map(|line| &line[prefix.len()..])
}

fn index_request(requests: &[Vec<String>]) -> &[String] {
    requests
        .iter()
        .find(|request| request[0].starts_with("GET /orbe/r/index.json "))
        .expect("an index request")
}

fn env_header(os_arch: &str, cmd: &str, ci: u8, agent: &str) -> String {
    format!("{os_arch} cmd={cmd} ci={ci} agent={agent}")
}

fn os_arch() -> String {
    let os = match std::env::consts::OS {
        "linux" | "macos" | "windows" => std::env::consts::OS,
        _ => "other",
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" | "aarch64" => std::env::consts::ARCH,
        _ => "other",
    };
    format!("os={os} arch={arch}")
}

fn state(home: &Path) -> Option<String> {
    fs::read_to_string(home.join("config").join("orbe").join("count")).ok()
}

#[test]
fn the_first_run_counts_once_and_says_so_once() {
    let proxy = Proxy::start();
    let home = tempfile::tempdir().unwrap();
    let first = orbe(&proxy, home.path(), &["search", "led"], &[]);
    assert!(first.ok, "{}", first.stderr);
    assert_eq!(first.stderr, NOTICE);
    let requests = proxy.take();
    let index = index_request(&requests);
    assert_eq!(
        header(index, "User-Agent"),
        Some(format!("orbe/{}", env!("CARGO_PKG_VERSION")).as_str())
    );
    assert_eq!(
        header(index, "X-Orbe-Env"),
        Some(env_header(&os_arch(), "search", 0, "none").as_str())
    );
    assert_eq!(header(index, "X-Orbe-Count"), Some("1"));
    let saved = state(home.path()).expect("the count file");
    let lines: Vec<&str> = saved.lines().collect();
    assert_eq!(lines.len(), 2, "{saved}");
    assert!(lines[0].starts_with("first-run 20"), "{saved}");
    assert!(lines[1].starts_with("counted-week 20"), "{saved}");

    // Without its copy of the index, orbe asks for it again.
    fs::remove_dir_all(home.path().join("cache")).unwrap();
    let second = orbe(&proxy, home.path(), &["search", "led"], &[]);
    assert!(second.ok, "{}", second.stderr);
    assert_eq!(second.stderr, "");
    let requests = proxy.take();
    let index = index_request(&requests);
    assert_eq!(
        header(index, "X-Orbe-Env"),
        Some(env_header(&os_arch(), "search", 0, "none").as_str())
    );
    assert_eq!(header(index, "X-Orbe-Count"), None);
    assert_eq!(state(home.path()), Some(saved));
}

#[test]
fn every_official_request_carries_the_facts_and_only_the_index_the_count() {
    let proxy = Proxy::start();
    let home = tempfile::tempdir().unwrap();
    let run = orbe(
        &proxy,
        home.path(),
        &["part", "led-5mm"],
        &[("AI_AGENT", "claude-code")],
    );
    assert!(run.ok, "{}", run.stderr);
    let requests = proxy.take();
    assert!(requests.len() > 1, "{requests:?}");
    for request in &requests {
        assert_eq!(
            header(request, "X-Orbe-Env"),
            Some(env_header(&os_arch(), "part", 0, "claude").as_str()),
            "{request:?}"
        );
        let is_index = request[0].starts_with("GET /orbe/r/index.json ");
        assert_eq!(
            header(request, "X-Orbe-Count").is_some(),
            is_index,
            "{request:?}"
        );
    }
}

#[test]
fn ci_sends_the_facts_but_never_the_count() {
    let proxy = Proxy::start();
    let home = tempfile::tempdir().unwrap();
    let run = orbe(&proxy, home.path(), &["search"], &[("CI", "true")]);
    assert!(run.ok, "{}", run.stderr);
    assert_eq!(run.stderr, "");
    let requests = proxy.take();
    let index = index_request(&requests);
    assert_eq!(
        header(index, "X-Orbe-Env"),
        Some(env_header(&os_arch(), "search", 1, "none").as_str())
    );
    assert_eq!(header(index, "X-Orbe-Count"), None);
    assert_eq!(state(home.path()), None);
}

#[test]
fn the_off_switches_and_orbe_registry_leave_the_request_as_it_was() {
    let proxy = Proxy::start();
    let counted = tempfile::tempdir().unwrap();
    let run = orbe(&proxy, counted.path(), &["search", "led"], &[]);
    assert!(run.ok, "{}", run.stderr);
    let plain: Vec<String> = index_request(&proxy.take())
        .iter()
        .filter(|line| !line.starts_with("X-Orbe-"))
        .cloned()
        .collect();
    let official = "https://orbefab.com/orbe/r/{name}.json";
    for env in [
        &[("DO_NOT_TRACK", "1")][..],
        &[("ORBE_NO_COUNT", "1")],
        &[("DO_NOT_TRACK", "true"), ("CI", "1")],
        &[("ORBE_REGISTRY", official)],
    ] {
        let home = tempfile::tempdir().unwrap();
        let run = orbe(&proxy, home.path(), &["search", "led"], env);
        assert!(run.ok, "{env:?}: {}", run.stderr);
        assert_eq!(run.stderr, "", "{env:?}");
        let requests = proxy.take();
        assert_eq!(index_request(&requests), plain.as_slice(), "{env:?}");
        assert_eq!(state(home.path()), None, "{env:?}");
        assert!(!home.path().join("config").exists(), "{env:?}");
    }
}

#[test]
fn a_broken_or_unwritable_count_file_changes_nothing_but_the_count() {
    let proxy = Proxy::start();
    let broken = tempfile::tempdir().unwrap();
    let path = broken.path().join("config").join("orbe").join("count");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "not a count file\n").unwrap();
    let run = orbe(&proxy, broken.path(), &["search", "led"], &[]);
    assert!(run.ok, "{}", run.stderr);
    assert_eq!(run.stderr, "");
    assert_eq!(
        header(index_request(&proxy.take()), "X-Orbe-Count"),
        Some("1")
    );
    assert!(state(broken.path()).unwrap().starts_with("first-run 20"));

    // A folder where the file should be can be neither read nor replaced.
    let blocked = tempfile::tempdir().unwrap();
    fs::create_dir_all(blocked.path().join("config").join("orbe").join("count")).unwrap();
    let run = orbe(&proxy, blocked.path(), &["search", "led"], &[]);
    assert!(run.ok, "{}", run.stderr);
    assert_eq!(run.stderr, "");
    let requests = proxy.take();
    let index = index_request(&requests);
    assert!(header(index, "X-Orbe-Env").is_some());
    assert_eq!(header(index, "X-Orbe-Count"), None);
}

#[test]
fn the_facts_follow_a_redirect_only_within_the_official_registry() {
    let proxy = Proxy::start();
    let env = env_header(&os_arch(), "search", 0, "none");
    // A redirect within the registry keeps the facts. The count went with the first request,
    // so the second does not send it again.
    let moved = "https://orbefab.com/orbe/r/index.json?moved";
    proxy.redirect("orbefab.com", "/orbe/r/index.json", moved);
    let home = tempfile::tempdir().unwrap();
    let run = orbe(&proxy, home.path(), &["search", "led"], &[]);
    assert!(run.ok, "{}", run.stderr);
    let requests = proxy.take();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!(requests[0][0], "GET /orbe/r/index.json HTTP/1.1");
    assert_eq!(header(&requests[0], "X-Orbe-Env"), Some(env.as_str()));
    assert_eq!(header(&requests[0], "X-Orbe-Count"), Some("1"));
    assert_eq!(requests[1][0], "GET /orbe/r/index.json?moved HTTP/1.1");
    assert_eq!(header(&requests[1], "Host"), Some("orbefab.com"));
    assert_eq!(header(&requests[1], "X-Orbe-Env"), Some(env.as_str()));
    assert_eq!(header(&requests[1], "X-Orbe-Count"), None);

    // A redirect to another host reaches it with neither header.
    let away = "https://other.example/orbe/r/index.json";
    proxy.redirect("orbefab.com", "/orbe/r/index.json", away);
    let home = tempfile::tempdir().unwrap();
    let run = orbe(&proxy, home.path(), &["search", "led"], &[]);
    assert!(run.ok, "{}", run.stderr);
    let requests = proxy.take();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!(header(&requests[0], "Host"), Some("orbefab.com"));
    assert_eq!(header(&requests[0], "X-Orbe-Count"), Some("1"));
    assert_eq!(header(&requests[1], "Host"), Some("other.example"));
    let sent: Vec<&String> = requests[1]
        .iter()
        .filter(|line| line.to_ascii_lowercase().starts_with("x-orbe-"))
        .collect();
    assert!(sent.is_empty(), "{:?}", requests[1]);
}
