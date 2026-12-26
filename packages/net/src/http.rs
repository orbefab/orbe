//! Deterministic HTTP/1.1 responder on top of a reliable byte stream: TCP port 80, and the TLS
//! 1.2 server on port 443.
//!
//! Buffers request headers and `Content-Length` bodies across arbitrary segment boundaries,
//! accepts origin-form and absolute-form request targets (RFC 9112 3.2.1–3.2.2), routes by
//! target authority or `Host` header (RFC 9110 7.2) and `(method, path)` against a declarative
//! route table, answers `Expect: 100-continue` before waiting for a body (RFC 9110 10.1.1),
//! keeps HTTP/1.1 connections alive unless `Connection: close` is requested, times out stalled
//! requests with `408 Request Timeout` (RFC 9110 15.5.9) and closes idle keep-alive
//! connections, returns `404` on an unknown host or path and `405` (with `Allow`) on a known
//! path with another method, and answers malformed or unsupported requests with `400`, `417`,
//! or `501` and closes the connection, with a row for the request, and resets a plain request
//! that names an HTTPS-only host. Chunked request bodies, gzip/deflate encodings and HTTP/2 are
//! excluded.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use orbe_model::Time;

use crate::{Event, Mac};

/// Plain HTTP port listened on when at least one non-TLS host is configured.
pub const HTTP_PORT: u16 = 80;
/// HTTPS port reserved for TLS hosts.
pub const HTTPS_PORT: u16 = 443;

/// Maximum buffered request header block size, inclusive of the terminating `\r\n\r\n`.
pub const MAX_HEADER_BYTES: usize = 8192;
/// Maximum number of request headers accepted by the parser.
pub const MAX_HEADERS: usize = 64;
/// Maximum request body size accepted via `Content-Length`.
pub const MAX_BODY_BYTES: usize = 65_536;

const SEC: u64 = 1_000_000_000_000;
/// Request timeout (60 s), matching nginx's `client_header_timeout` and `client_body_timeout`
/// defaults. Bounds the whole header block from accept (or the first byte of a subsequent
/// keep-alive or pipelined request) without restarting per chunk, and resets on each received
/// chunk while a request body is incomplete; on expiry the server replies `408 Request Timeout`
/// (RFC 9110 section 15.5.9) with `Connection: close` and closes.
pub const REQUEST_TIMEOUT_PS: u64 = 60 * SEC;
/// Keep-alive idle timeout (75 s), matching nginx's `keepalive_timeout` default. Measured from
/// completion of the last request on a persistent connection; on expiry the server closes
/// cleanly without sending `408`.
pub const KEEPALIVE_TIMEOUT_PS: u64 = 75 * SEC;

fn add_time(at: Time, delta_ps: u64) -> Option<Time> {
    at.as_ps().checked_add(delta_ps).map(Time::from_ps)
}

/// Transport scheme for an HTTP virtual host or recorded exchange.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HttpScheme {
    Http,
    Https,
}

impl HttpScheme {
    pub const fn as_str(self) -> &'static str {
        match self {
            HttpScheme::Http => "http",
            HttpScheme::Https => "https",
        }
    }

    pub const fn default_port(self) -> u16 {
        match self {
            HttpScheme::Http => HTTP_PORT,
            HttpScheme::Https => HTTPS_PORT,
        }
    }
}

impl fmt::Display for HttpScheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// HTTP methods supported in declarative route tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
}

impl HttpMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
            HttpMethod::Patch => "PATCH",
            HttpMethod::Delete => "DELETE",
            HttpMethod::Head => "HEAD",
        }
    }

    /// Parses an exact uppercase HTTP method token into a supported [`HttpMethod`].
    pub fn parse(token: &str) -> Option<HttpMethod> {
        match token {
            "GET" => Some(HttpMethod::Get),
            "POST" => Some(HttpMethod::Post),
            "PUT" => Some(HttpMethod::Put),
            "PATCH" => Some(HttpMethod::Patch),
            "DELETE" => Some(HttpMethod::Delete),
            "HEAD" => Some(HttpMethod::Head),
            _ => None,
        }
    }
}

impl fmt::Display for HttpMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Response body and content type for a declarative HTTP route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpBody {
    /// Plain-text response (`Content-Type: text/plain; charset=utf-8`).
    Text(String),
    /// Compact deterministic JSON response (`Content-Type: application/json`).
    Json(String),
}

impl HttpBody {
    pub const fn content_type(&self) -> &'static str {
        match self {
            HttpBody::Text(_) => "text/plain; charset=utf-8",
            HttpBody::Json(_) => "application/json",
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        match self {
            HttpBody::Text(s) | HttpBody::Json(s) => s.as_bytes(),
        }
    }
}

/// One declarative HTTP route response: status code and body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRoute {
    status: u16,
    body: HttpBody,
}

impl HttpRoute {
    pub fn new(status: u16, body: HttpBody) -> HttpRoute {
        HttpRoute { status, body }
    }

    /// Plain-text response with `status` and `body`.
    pub fn text(status: u16, body: impl Into<String>) -> HttpRoute {
        HttpRoute {
            status,
            body: HttpBody::Text(body.into()),
        }
    }

    /// JSON response with `status` and compact JSON `body`.
    pub fn json(status: u16, body: impl Into<String>) -> HttpRoute {
        HttpRoute {
            status,
            body: HttpBody::Json(body.into()),
        }
    }

    /// Empty plain-text response with `status`.
    pub fn empty(status: u16) -> HttpRoute {
        HttpRoute::text(status, "")
    }

    /// `200 OK` plain-text response.
    pub fn ok(body: impl Into<String>) -> HttpRoute {
        HttpRoute::text(200, body)
    }

    /// `200 OK` JSON response.
    pub fn ok_json(body: impl Into<String>) -> HttpRoute {
        HttpRoute::json(200, body)
    }

    pub const fn status(&self) -> u16 {
        self.status
    }

    pub fn body(&self) -> &HttpBody {
        &self.body
    }
}

/// One configured virtual host and its declarative routes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpHost {
    hostname: String,
    tls: bool,
    routes: BTreeMap<String, BTreeMap<HttpMethod, HttpRoute>>,
}

impl HttpHost {
    /// Creates a plain HTTP virtual host (served on port 80).
    pub fn new(hostname: impl Into<String>) -> HttpHost {
        HttpHost {
            hostname: hostname.into().to_ascii_lowercase(),
            tls: false,
            routes: BTreeMap::new(),
        }
    }

    /// Creates an HTTPS virtual host (served on port 443 only, never port 80).
    pub fn tls(hostname: impl Into<String>) -> HttpHost {
        HttpHost {
            hostname: hostname.into().to_ascii_lowercase(),
            tls: true,
            routes: BTreeMap::new(),
        }
    }

    /// Registers a route for `(method, path)`. Paths without a leading `/` get one prepended.
    pub fn route(
        mut self,
        method: HttpMethod,
        path: impl Into<String>,
        route: HttpRoute,
    ) -> HttpHost {
        let path = path.into();
        let normalized = if path.starts_with('/') {
            path
        } else {
            format!("/{path}")
        };
        self.routes
            .entry(normalized)
            .or_default()
            .insert(method, route);
        self
    }

    pub fn hostname(&self) -> &str {
        &self.hostname
    }

    pub const fn is_tls(&self) -> bool {
        self.tls
    }
}

/// Result of matching a request against an [`HttpTable`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RouteMatch<'a> {
    Matched(&'a HttpRoute),
    MethodNotAllowed(Vec<HttpMethod>),
    NotFound,
}

/// Declarative virtual-host route table shared behind `Arc<Config>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpTable {
    hosts: BTreeMap<String, HttpHost>,
}

impl HttpTable {
    pub fn new() -> HttpTable {
        HttpTable::default()
    }

    /// Inserts or replaces a virtual host configuration.
    pub fn insert(&mut self, host: HttpHost) {
        self.hosts.insert(host.hostname.clone(), host);
    }

    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty()
    }

    /// Whether any non-TLS host is configured (meaning port 80 should accept HTTP).
    pub fn has_plain_hosts(&self) -> bool {
        self.hosts.values().any(|h| !h.tls)
    }

    /// Whether any TLS host is configured (meaning port 443 should accept HTTPS).
    pub fn has_tls_hosts(&self) -> bool {
        self.hosts.values().any(|h| h.tls)
    }

    /// Configured TLS hostnames in sorted order.
    pub(crate) fn tls_hostnames(&self) -> impl Iterator<Item = &str> {
        self.hosts
            .values()
            .filter(|h| h.tls)
            .map(|h| h.hostname.as_str())
    }

    /// Configured hostnames in deterministic sorted order.
    pub fn hostnames(&self) -> impl Iterator<Item = &str> {
        self.hosts.keys().map(String::as_str)
    }

    pub fn get(&self, hostname: &str) -> Option<&HttpHost> {
        self.hosts.get(&hostname.to_ascii_lowercase())
    }

    /// Matches `(scheme, host, method, path)`. Plain HTTP never matches `tls: true` hosts,
    /// and HTTPS never matches `tls: false` hosts.
    pub(crate) fn lookup(
        &self,
        scheme: HttpScheme,
        host: &str,
        method: &str,
        path: &str,
    ) -> RouteMatch<'_> {
        let want_tls = scheme == HttpScheme::Https;
        let Some(host_cfg) = self.hosts.get(host).filter(|h| h.tls == want_tls) else {
            return RouteMatch::NotFound;
        };
        let Some(methods) = host_cfg.routes.get(path) else {
            return RouteMatch::NotFound;
        };
        if let Some(m) = HttpMethod::parse(method)
            && let Some(route) = methods.get(&m)
        {
            return RouteMatch::Matched(route);
        }
        RouteMatch::MethodNotAllowed(methods.keys().copied().collect())
    }
}

/// One completed HTTP exchange recorded by the router's HTTP responder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRecord {
    pub at: Time,
    pub sta: Mac,
    pub scheme: HttpScheme,
    pub method: String,
    pub host: String,
    pub path: String,
    pub query: Option<String>,
    pub status: u16,
    pub body: Vec<u8>,
}

impl HttpRecord {
    /// Request body decoded as UTF-8 (lossily if non-UTF-8 bytes were sent).
    pub fn body_text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.body)
    }
}

/// Output emitted by [`HttpConn::feed`], [`HttpConn::on_eof`], or [`HttpConn::on_timeout`].
#[derive(Default)]
pub(crate) struct HttpOutput {
    pub(crate) bytes: Vec<u8>,
    pub(crate) records: Vec<HttpRecord>,
    pub(crate) events: Vec<Event>,
    pub(crate) close: bool,
    /// Reset the connection after `bytes` are written: a plain request named a host that
    /// serves HTTPS only.
    pub(crate) abort: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedHead {
    method: String,
    host: String,
    path: String,
    query: Option<String>,
    content_length: usize,
    keep_alive: bool,
    expect_100: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ConnPhase {
    /// Buffering request line and headers until `\r\n\r\n`.
    Headers,
    /// Headers parsed; buffering `content_length` body bytes.
    Body(ParsedHead),
    /// Sent a closing response (`Connection: close` or protocol error); ignore further input.
    Closing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HttpTimer {
    None,
    /// Waiting for the first request after accept or the remainder of an incomplete request.
    Request(Time),
    /// Idle keep-alive connection waiting for the next request.
    KeepAlive(Time),
}

impl HttpTimer {
    fn deadline(self) -> Option<Time> {
        match self {
            HttpTimer::None => None,
            HttpTimer::Request(at) | HttpTimer::KeepAlive(at) => Some(at),
        }
    }

    fn arm_request(at: Time) -> HttpTimer {
        match add_time(at, REQUEST_TIMEOUT_PS) {
            Some(deadline) => HttpTimer::Request(deadline),
            None => HttpTimer::None,
        }
    }

    fn arm_keep_alive(at: Time) -> HttpTimer {
        match add_time(at, KEEPALIVE_TIMEOUT_PS) {
            Some(deadline) => HttpTimer::KeepAlive(deadline),
            None => HttpTimer::None,
        }
    }
}

/// Per-connection HTTP/1.1 parser and responder state machine.
///
/// Transport-agnostic: port 80 feeds plaintext TCP bytes directly with [`HttpScheme::Http`],
/// and a TLS wrapper on port 443 can feed decrypted application bytes with [`HttpScheme::Https`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HttpConn {
    sta: Mac,
    scheme: HttpScheme,
    buf: Vec<u8>,
    phase: ConnPhase,
    timer: HttpTimer,
}

impl HttpConn {
    pub(crate) fn new(sta: Mac, scheme: HttpScheme, at: Time) -> HttpConn {
        HttpConn {
            sta,
            scheme,
            buf: Vec::new(),
            phase: ConnPhase::Headers,
            timer: HttpTimer::arm_request(at),
        }
    }

    pub(crate) fn is_closing(&self) -> bool {
        self.phase == ConnPhase::Closing
    }

    pub(crate) fn deadline(&self) -> Option<Time> {
        self.timer.deadline()
    }

    /// Feeds newly received bytes from the peer and returns any serialized HTTP responses,
    /// completed request records/events, and whether the transport should be closed afterwards.
    pub(crate) fn feed(&mut self, at: Time, table: &HttpTable, incoming: &[u8]) -> HttpOutput {
        let mut out = HttpOutput::default();
        if self.phase == ConnPhase::Closing || incoming.is_empty() {
            return out;
        }
        self.buf.extend_from_slice(incoming);

        loop {
            match &self.phase {
                ConnPhase::Closing => break,
                ConnPhase::Headers => {
                    if self.buf.is_empty() {
                        break;
                    }
                    match parse_head(&self.buf, self.scheme) {
                        HeadResult::Partial => {
                            // MAX_HEADER_BYTES is inclusive of the terminating `\r\n\r\n`, so
                            // reaching the limit without a terminator can never fit.
                            if self.buf.len() >= MAX_HEADER_BYTES {
                                self.fail(&mut out, 400);
                            }
                            break;
                        }
                        HeadResult::Error(status) => {
                            self.fail(&mut out, status);
                            break;
                        }
                        HeadResult::Complete {
                            mut head,
                            header_end,
                        } => {
                            // A host with `tls` serves port 443 only, so a plain request for
                            // it on port 80 gets a reset.
                            if self.scheme == HttpScheme::Http
                                && table.get(&head.host).is_some_and(HttpHost::is_tls)
                            {
                                self.phase = ConnPhase::Closing;
                                self.timer = HttpTimer::None;
                                self.buf.clear();
                                out.abort = true;
                                break;
                            }
                            self.buf.drain(..header_end);
                            if head.expect_100 && self.buf.len() < head.content_length {
                                match table.lookup(
                                    self.scheme,
                                    &head.host,
                                    &head.method,
                                    &head.path,
                                ) {
                                    RouteMatch::Matched(_) => {
                                        out.bytes
                                            .extend_from_slice(b"HTTP/1.1 100 Continue\r\n\r\n");
                                        self.phase = ConnPhase::Body(head);
                                    }
                                    RouteMatch::MethodNotAllowed(_) | RouteMatch::NotFound => {
                                        // RFC 9110 10.1.1 / RFC 9112 9.6: answering before
                                        // reading the body must close so framing stays in sync.
                                        head.keep_alive = false;
                                        self.dispatch(at, table, head, Vec::new(), &mut out);
                                        self.phase = ConnPhase::Closing;
                                        self.timer = HttpTimer::None;
                                        self.buf.clear();
                                        out.close = true;
                                        break;
                                    }
                                }
                            } else {
                                self.phase = ConnPhase::Body(head);
                            }
                        }
                    }
                }
                ConnPhase::Body(head) => {
                    if self.buf.len() < head.content_length {
                        break;
                    }
                    let body_len = head.content_length;
                    let keep_alive = head.keep_alive;
                    let body: Vec<u8> = self.buf.drain(..body_len).collect();
                    let next_phase = if keep_alive {
                        ConnPhase::Headers
                    } else {
                        ConnPhase::Closing
                    };
                    let ConnPhase::Body(head) = std::mem::replace(&mut self.phase, next_phase)
                    else {
                        unreachable!();
                    };
                    // Clear the finished request's timer so any pipelined header starts a fresh 60 s deadline.
                    self.timer = HttpTimer::None;
                    self.dispatch(at, table, head, body, &mut out);
                    if !keep_alive {
                        out.close = true;
                        self.buf.clear();
                        break;
                    }
                }
            }
        }

        self.timer = match &self.phase {
            ConnPhase::Closing => HttpTimer::None,
            ConnPhase::Body(_) => HttpTimer::arm_request(at),
            ConnPhase::Headers if !self.buf.is_empty() => match self.timer {
                HttpTimer::Request(_) => self.timer,
                HttpTimer::None | HttpTimer::KeepAlive(_) => HttpTimer::arm_request(at),
            },
            ConnPhase::Headers => HttpTimer::arm_keep_alive(at),
        };

        out
    }

    /// Handles a fired request or keep-alive idle deadline.
    pub(crate) fn on_timeout(&mut self) -> HttpOutput {
        let mut out = HttpOutput::default();
        match self.timer {
            HttpTimer::None => {}
            HttpTimer::Request(_) => {
                self.fail(&mut out, 408);
            }
            HttpTimer::KeepAlive(_) => {
                self.phase = ConnPhase::Closing;
                self.timer = HttpTimer::None;
                self.buf.clear();
                out.close = true;
            }
        }
        out
    }

    /// Handles a peer half-close (TCP FIN or TLS `close_notify`).
    ///
    /// An idle keep-alive connection closes cleanly without sending an error response; a
    /// connection with partial headers or a truncated `Content-Length` body gets `400 Bad Request`
    /// before closing.
    pub(crate) fn on_eof(&mut self) -> HttpOutput {
        let mut out = HttpOutput::default();
        match &self.phase {
            ConnPhase::Closing => {}
            ConnPhase::Headers if self.buf.is_empty() => {
                self.phase = ConnPhase::Closing;
                self.timer = HttpTimer::None;
                out.close = true;
            }
            ConnPhase::Headers | ConnPhase::Body(_) => {
                self.fail(&mut out, 400);
            }
        }
        out
    }

    /// Answers `status` and closes. A request begun gets an [`Event::Http`] row, with the
    /// method, host and path as far as they were read, and no record, since no route answered
    /// it. A connection that sent nothing made no request, so it gets no row.
    fn fail(&mut self, out: &mut HttpOutput, status: u16) {
        let read = match &self.phase {
            ConnPhase::Body(head) => {
                Some((head.method.clone(), head.host.clone(), head.path.clone()))
            }
            ConnPhase::Headers if self.buf.is_empty() => None,
            ConnPhase::Headers | ConnPhase::Closing => Some(read_so_far(&self.buf, self.scheme)),
        };
        if let Some((method, host, path)) = read {
            out.events.push(Event::Http {
                sta: self.sta,
                scheme: self.scheme,
                method,
                host,
                path,
                status,
                body: String::new(),
            });
        }
        let reason = reason_phrase(status);
        write_response(
            &mut out.bytes,
            status,
            "text/plain; charset=utf-8",
            reason.as_bytes(),
            None,
            false,
            false,
        );
        self.phase = ConnPhase::Closing;
        self.timer = HttpTimer::None;
        self.buf.clear();
        out.close = true;
    }

    fn dispatch(
        &self,
        at: Time,
        table: &HttpTable,
        head: ParsedHead,
        body: Vec<u8>,
        out: &mut HttpOutput,
    ) {
        let is_head = head.method == "HEAD";
        let status = match table.lookup(self.scheme, &head.host, &head.method, &head.path) {
            RouteMatch::Matched(route) => {
                write_response(
                    &mut out.bytes,
                    route.status,
                    route.body.content_type(),
                    route.body.as_bytes(),
                    None,
                    head.keep_alive,
                    is_head,
                );
                route.status
            }
            RouteMatch::MethodNotAllowed(allowed) => {
                write_response(
                    &mut out.bytes,
                    405,
                    "text/plain; charset=utf-8",
                    b"Method Not Allowed",
                    Some(&allowed),
                    head.keep_alive,
                    is_head,
                );
                405
            }
            RouteMatch::NotFound => {
                write_response(
                    &mut out.bytes,
                    404,
                    "text/plain; charset=utf-8",
                    b"Not Found",
                    None,
                    head.keep_alive,
                    is_head,
                );
                404
            }
        };

        let body_text = String::from_utf8_lossy(&body).into_owned();
        out.events.push(Event::Http {
            sta: self.sta,
            scheme: self.scheme,
            method: head.method.clone(),
            host: head.host.clone(),
            path: head.path.clone(),
            status,
            body: body_text,
        });
        out.records.push(HttpRecord {
            at,
            sta: self.sta,
            scheme: self.scheme,
            method: head.method,
            host: head.host,
            path: head.path,
            query: head.query,
            status,
            body,
        });
    }
}

enum HeadResult {
    Partial,
    Complete { head: ParsedHead, header_end: usize },
    Error(u16),
}

/// The method, host and path of the request head in `buf` that could not be parsed whole, each
/// empty where it was not read: the request line's first two words, and the target's host or
/// the `Host` header.
fn read_so_far(buf: &[u8], scheme: HttpScheme) -> (String, String, String) {
    let text = String::from_utf8_lossy(buf);
    let mut lines = text.split("\r\n");
    let mut words = lines.next().unwrap_or("").split(' ');
    let method = words.next().unwrap_or("").to_string();
    let target = words.next().unwrap_or("");
    let (target_host, path) = match parse_request_target(target, scheme) {
        Some((host, path, _)) => (host, path),
        None => (None, target.to_string()),
    };
    let header = lines
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("host"))
        .and_then(|(_, value)| parse_host_header(trim_ows(value), scheme.default_port()));
    (method, target_host.or(header).unwrap_or_default(), path)
}

fn parse_head(buf: &[u8], scheme: HttpScheme) -> HeadResult {
    let mut slots = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut req = httparse::Request::new(&mut slots);
    let header_end = match req.parse(buf) {
        Ok(httparse::Status::Complete(end)) => end,
        Ok(httparse::Status::Partial) => return HeadResult::Partial,
        Err(_) => return HeadResult::Error(400),
    };
    if header_end > MAX_HEADER_BYTES {
        return HeadResult::Error(400);
    }

    let (Some(method), Some(target), Some(version)) = (req.method, req.path, req.version) else {
        return HeadResult::Error(400);
    };
    if !matches!(version, 0 | 1) {
        return HeadResult::Error(400);
    }
    let Some((target_host, path, query)) = parse_request_target(target, scheme) else {
        return HeadResult::Error(400);
    };

    let mut host: Option<String> = None;
    let mut content_length: Option<usize> = None;
    let mut has_transfer_encoding = false;
    let mut empty_transfer_encoding = false;
    let mut unsupported_content_encoding = false;
    let mut saw_close = false;
    let mut saw_keep_alive = false;
    let mut expect_100 = false;
    let mut expect_failed = false;

    for header in req.headers.iter() {
        let Ok(raw_value) = std::str::from_utf8(header.value) else {
            return HeadResult::Error(400);
        };
        let value = trim_ows(raw_value);
        if header.name.eq_ignore_ascii_case("host") {
            if host.is_some() {
                // RFC 9112 3.2: more than one Host header is 400.
                return HeadResult::Error(400);
            }
            let Some(parsed_host) = parse_host_header(value, scheme.default_port()) else {
                return HeadResult::Error(400);
            };
            host = Some(parsed_host);
        } else if header.name.eq_ignore_ascii_case("content-length") {
            let Some(parsed_len) = parse_content_length(value, content_length) else {
                return HeadResult::Error(400);
            };
            content_length = Some(parsed_len);
        } else if header.name.eq_ignore_ascii_case("transfer-encoding") {
            has_transfer_encoding = true;
            if value.is_empty() {
                empty_transfer_encoding = true;
            }
        } else if header.name.eq_ignore_ascii_case("content-encoding") {
            for token in value.split(',') {
                let t = trim_ows(token);
                if !t.is_empty() && !t.eq_ignore_ascii_case("identity") {
                    unsupported_content_encoding = true;
                }
            }
        } else if header.name.eq_ignore_ascii_case("connection") {
            for token in value.split(',') {
                let t = trim_ows(token);
                if t.eq_ignore_ascii_case("close") {
                    saw_close = true;
                } else if t.eq_ignore_ascii_case("keep-alive") {
                    saw_keep_alive = true;
                }
            }
        } else if header.name.eq_ignore_ascii_case("expect") {
            // RFC 9110 10.1.1 & 5.6.1.2: Expect is a list whose empty elements MUST be ignored;
            // `100-continue` is case-insensitive and any other expectation returns 417.
            for token in value.split(',') {
                let t = trim_ows(token);
                if t.is_empty() {
                    continue;
                }
                if t.eq_ignore_ascii_case("100-continue") {
                    expect_100 = true;
                } else {
                    expect_failed = true;
                }
            }
        }
    }

    // RFC 9112 6.3: Transfer-Encoding combined with Content-Length is a framing error (400);
    // Transfer-Encoding alone (chunked, gzip, etc.) is not implemented (501).
    if has_transfer_encoding {
        if content_length.is_some() || empty_transfer_encoding {
            return HeadResult::Error(400);
        }
        return HeadResult::Error(501);
    }
    if unsupported_content_encoding {
        return HeadResult::Error(501);
    }

    // RFC 9112 3.2: HTTP/1.1 requests MUST include a valid Host header.
    // RFC 9112 3.2.2 & RFC 9110 7.2: an absolute-form target's authority replaces Host.
    let host = match (host, target_host) {
        (None, _) if version == 1 => return HeadResult::Error(400),
        (_, Some(th)) => th,
        (Some(h), None) => h,
        (None, None) => String::new(),
    };

    let content_length = content_length.unwrap_or(0);
    if content_length > MAX_BODY_BYTES {
        return HeadResult::Error(400);
    }

    if expect_failed {
        return HeadResult::Error(417);
    }

    let keep_alive = if version == 1 {
        !saw_close
    } else {
        saw_keep_alive && !saw_close
    };

    HeadResult::Complete {
        head: ParsedHead {
            method: method.to_string(),
            host,
            path,
            query,
            content_length,
            keep_alive,
            // RFC 9110 10.1.1: ignore 100-continue on HTTP/1.0 requests.
            expect_100: expect_100 && version == 1,
        },
        header_end,
    }
}

/// Parses an origin-form (RFC 9112 3.2.1) or absolute-form (RFC 9112 3.2.2) request-target.
///
/// Returns `(target_host, path, query)`. `target_host` is `Some` for absolute-form targets,
/// whose authority replaces the `Host` header for routing (RFC 9110 7.2).
fn parse_request_target(
    target: &str,
    scheme: HttpScheme,
) -> Option<(Option<String>, String, Option<String>)> {
    if target.starts_with('/') {
        let (path, query) = split_path_query(target);
        return Some((None, path, query));
    }
    let (uri_scheme, rest) = target.split_once("://")?;
    if !uri_scheme.eq_ignore_ascii_case(scheme.as_str()) || rest.contains('#') {
        return None;
    }
    let auth_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let host = parse_host_header(&rest[..auth_end], scheme.default_port())?;
    let tail = &rest[auth_end..];
    let (path, query) = if tail.is_empty() {
        ("/".to_string(), None)
    } else if let Some(q) = tail.strip_prefix('?') {
        ("/".to_string(), Some(q.to_string()))
    } else {
        split_path_query(tail)
    };
    Some((Some(host), path, query))
}

fn split_path_query(target: &str) -> (String, Option<String>) {
    match target.split_once('?') {
        Some((p, q)) => (p.to_string(), Some(q.to_string())),
        None => (target.to_string(), None),
    }
}

/// Trims HTTP optional whitespace (SP and HTAB, RFC 9110 5.6.3).
fn trim_ows(s: &str) -> &str {
    s.trim_matches([' ', '\t'])
}

/// Parses an HTTP `Host` header value, stripping the scheme's default port and normalizing to
/// ASCII lowercase. Returns `None` on invalid syntax.
fn parse_host_header(value: &str, default_port: u16) -> Option<String> {
    if value.is_empty()
        || !value
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'/' | b'@' | b'?' | b'#' | b'\\'))
    {
        return None;
    }
    let (host, port) = match value.split_once(':') {
        // RFC 3986 3.2.3 & RFC 9110 4.2.3: an empty port means the scheme's default port.
        Some((h, "")) if !h.is_empty() => (h, None),
        Some((h, p)) => {
            if h.is_empty() || p.contains(':') || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let port = p.parse::<u16>().ok()?;
            (h, Some(port))
        }
        None => (value, None),
    };
    let lower = host.to_ascii_lowercase();
    match port {
        Some(p) if p != default_port => Some(format!("{lower}:{p}")),
        _ => Some(lower),
    }
}

/// Parses one `Content-Length` header value (possibly comma-separated) and verifies every value
/// agrees with `existing` (RFC 9112 6.3).
fn parse_content_length(value: &str, mut existing: Option<usize>) -> Option<usize> {
    if value.is_empty() {
        return None;
    }
    for part in value.split(',') {
        let item = trim_ows(part);
        if item.is_empty() || !item.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n = item.parse::<usize>().ok()?;
        match existing {
            Some(prev) if prev != n => return None,
            _ => existing = Some(n),
        }
    }
    existing
}

fn write_response(
    out: &mut Vec<u8>,
    status: u16,
    content_type: &str,
    body: &[u8],
    allow: Option<&[HttpMethod]>,
    keep_alive: bool,
    is_head: bool,
) {
    let reason = reason_phrase(status);
    let no_body_status = (100..200).contains(&status) || status == 204 || status == 304;
    let omit_content_length = (100..200).contains(&status) || status == 204;

    let mut head = String::with_capacity(128);
    let _ = write!(head, "HTTP/1.1 {status:03} {reason}\r\n");
    if !omit_content_length {
        if !no_body_status || !body.is_empty() {
            let _ = write!(head, "Content-Type: {content_type}\r\n");
        }
        let _ = write!(head, "Content-Length: {}\r\n", body.len());
    }
    if let Some(methods) = allow
        && !methods.is_empty()
    {
        head.push_str("Allow: ");
        for (i, method) in methods.iter().enumerate() {
            if i > 0 {
                head.push_str(", ");
            }
            head.push_str(method.as_str());
        }
        head.push_str("\r\n");
    }
    let connection = if keep_alive { "keep-alive" } else { "close" };
    let _ = write!(head, "Connection: {connection}\r\n\r\n");

    out.extend_from_slice(head.as_bytes());
    if !is_head && !no_body_status {
        out.extend_from_slice(body);
    }
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        417 => "Expectation Failed",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => "Status",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STA: Mac = Mac([0x02, 0, 0, 0, 0, 1]);

    fn sample_table() -> HttpTable {
        let mut table = HttpTable::new();
        table.insert(
            HttpHost::new("plain.orbe.test")
                .route(HttpMethod::Get, "/config", HttpRoute::ok_json(r#"{"n":5}"#))
                .route(
                    HttpMethod::Post,
                    "/readings",
                    HttpRoute::text(201, "created"),
                )
                .route(HttpMethod::Head, "/config", HttpRoute::ok("ignored-body")),
        );
        table.insert(HttpHost::tls("api.orbe.test").route(
            HttpMethod::Post,
            "/readings",
            HttpRoute::text(201, "tls-ok"),
        ));
        table
    }

    #[test]
    fn route_table_separates_http_and_https_hosts() {
        let table = sample_table();
        assert!(table.has_plain_hosts());
        assert!(table.has_tls_hosts());
        assert!(matches!(
            table.lookup(HttpScheme::Http, "plain.orbe.test", "GET", "/config"),
            RouteMatch::Matched(r) if r.status() == 200
        ));
        assert_eq!(
            table.lookup(HttpScheme::Http, "api.orbe.test", "POST", "/readings"),
            RouteMatch::NotFound
        );
        assert!(matches!(
            table.lookup(HttpScheme::Https, "api.orbe.test", "POST", "/readings"),
            RouteMatch::Matched(r) if r.status() == 201
        ));
        assert_eq!(
            table.lookup(HttpScheme::Https, "plain.orbe.test", "GET", "/config"),
            RouteMatch::NotFound
        );
        assert_eq!(
            table.lookup(HttpScheme::Http, "plain.orbe.test", "DELETE", "/config"),
            RouteMatch::MethodNotAllowed(vec![HttpMethod::Get, HttpMethod::Head])
        );
    }

    #[test]
    fn host_header_normalizes_case_and_default_port() {
        assert_eq!(
            parse_host_header("Plain.Orbe.Test:80", 80).as_deref(),
            Some("plain.orbe.test")
        );
        assert_eq!(
            parse_host_header("Plain.Orbe.Test:", 80).as_deref(),
            Some("plain.orbe.test")
        );
        assert_eq!(
            parse_host_header("Plain.Orbe.Test:8080", 80).as_deref(),
            Some("plain.orbe.test:8080")
        );
        assert_eq!(
            parse_host_header("api.orbe.test:443", 443).as_deref(),
            Some("api.orbe.test")
        );
        assert_eq!(
            parse_host_header("api.orbe.test:", 443).as_deref(),
            Some("api.orbe.test")
        );
        for bad in [
            "", ":", ":80", "a::", "a:b", "a:99999", "a b", "a/b", "a:80:80", "[::1]", "[::1]:80",
        ] {
            assert_eq!(parse_host_header(bad, 80), None, "{bad:?}");
        }
    }

    #[test]
    fn single_byte_chunks_produce_same_output_as_whole_request() {
        let table = sample_table();
        let req = b"POST /readings?src=s3 HTTP/1.1\r\nHost: PLAIN.ORBE.TEST:80\r\nContent-Length: 13\r\n\r\n{\"temp\":25.0}";

        let mut whole = HttpConn::new(STA, HttpScheme::Http, Time::ZERO);
        let out_whole = whole.feed(Time::from_ps(10), &table, req);
        assert!(!out_whole.close);
        assert_eq!(out_whole.records.len(), 1);
        assert_eq!(out_whole.records[0].path, "/readings");
        assert_eq!(out_whole.records[0].query.as_deref(), Some("src=s3"));
        assert_eq!(out_whole.records[0].host, "plain.orbe.test");
        assert_eq!(out_whole.records[0].body, br#"{"temp":25.0}"#);

        let mut bytewise = HttpConn::new(STA, HttpScheme::Http, Time::ZERO);
        let mut combined_bytes = Vec::new();
        let mut combined_records = Vec::new();
        let mut combined_events = Vec::new();
        for b in req {
            let out = bytewise.feed(Time::from_ps(10), &table, std::slice::from_ref(b));
            combined_bytes.extend(out.bytes);
            combined_records.extend(out.records);
            combined_events.extend(out.events);
            assert!(!out.close);
        }
        assert_eq!(combined_bytes, out_whole.bytes);
        assert_eq!(combined_records, out_whole.records);
        assert_eq!(combined_events, out_whole.events);
        assert_eq!(bytewise, whole);
    }

    #[test]
    fn eof_with_truncated_body_returns_400() {
        let table = sample_table();
        let mut conn = HttpConn::new(STA, HttpScheme::Http, Time::ZERO);
        let req =
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 20\r\n\r\nshort";
        let out1 = conn.feed(Time::from_ps(10), &table, req);
        assert!(out1.bytes.is_empty());
        assert!(!out1.close);

        let out2 = conn.on_eof();
        assert!(out2.close);
        assert!(out2.records.is_empty());
        assert_eq!(
            out2.events,
            [Event::Http {
                sta: STA,
                scheme: HttpScheme::Http,
                method: "POST".to_string(),
                host: "plain.orbe.test".to_string(),
                path: "/readings".to_string(),
                status: 400,
                body: String::new(),
            }]
        );
        let text = String::from_utf8(out2.bytes).unwrap();
        assert!(text.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{text}");
        assert!(text.contains("Connection: close\r\n"), "{text}");
    }

    /// A chunked POST gets 501 and a row with what was read of its head, so the warnings and
    /// `network contains` see it. An earlier responder wrote the 501 with no row.
    #[test]
    fn a_refused_request_gets_a_row() {
        let table = sample_table();
        let mut conn = HttpConn::new(STA, HttpScheme::Http, Time::ZERO);
        let req = b"POST /readings HTTP/1.1\r\nHost: Plain.Orbe.Test:80\r\nTransfer-Encoding: chunked\r\n\r\n";
        let out = conn.feed(Time::from_ps(10), &table, req);
        assert!(out.close);
        assert!(out.records.is_empty());
        assert_eq!(
            out.events,
            [Event::Http {
                sta: STA,
                scheme: HttpScheme::Http,
                method: "POST".to_string(),
                host: "plain.orbe.test".to_string(),
                path: "/readings".to_string(),
                status: 501,
                body: String::new(),
            }]
        );

        // A head cut short at its 408 names what was read. An idle connection names nothing.
        let mut slow = HttpConn::new(STA, HttpScheme::Http, Time::ZERO);
        let _ = slow.feed(Time::from_ps(10), &table, b"GET /con");
        let out = slow.on_timeout();
        let [
            Event::Http {
                method,
                host,
                path,
                status: 408,
                ..
            },
        ] = &out.events[..]
        else {
            panic!("{:?}", out.events);
        };
        assert_eq!([method, host, path], ["GET", "", "/con"]);
        let mut idle = HttpConn::new(STA, HttpScheme::Http, Time::ZERO);
        assert!(idle.on_timeout().events.is_empty());
    }

    #[test]
    fn request_target_accepts_origin_and_absolute_form() {
        assert_eq!(
            parse_request_target("/config?v=2", HttpScheme::Http),
            Some((None, "/config".to_string(), Some("v=2".to_string())))
        );
        assert_eq!(
            parse_request_target("HTTP://Plain.Orbe.Test:80/config?v=2", HttpScheme::Http),
            Some((
                Some("plain.orbe.test".to_string()),
                "/config".to_string(),
                Some("v=2".to_string())
            ))
        );
        assert_eq!(
            parse_request_target("https://api.orbe.test:443", HttpScheme::Https),
            Some((Some("api.orbe.test".to_string()), "/".to_string(), None))
        );
        assert_eq!(
            parse_request_target("http://plain.orbe.test:/config", HttpScheme::Http),
            Some((
                Some("plain.orbe.test".to_string()),
                "/config".to_string(),
                None
            ))
        );
        for bad in [
            "relative/path",
            "https://plain.orbe.test/config",
            "http://user@plain.orbe.test/config",
            "http:///config",
            "http://plain.orbe.test/config#frag",
        ] {
            assert_eq!(parse_request_target(bad, HttpScheme::Http), None, "{bad:?}");
        }
    }

    #[test]
    fn request_and_keepalive_timers_saturate_and_fire() {
        let table = sample_table();
        let mut conn = HttpConn::new(STA, HttpScheme::Http, Time::from_ps(100));
        assert_eq!(
            conn.deadline(),
            Some(Time::from_ps(100 + REQUEST_TIMEOUT_PS))
        );
        let out = conn.on_timeout();
        assert!(out.close);
        assert_eq!(conn.deadline(), None);
        let text = String::from_utf8(out.bytes).unwrap();
        assert!(
            text.starts_with("HTTP/1.1 408 Request Timeout\r\n"),
            "{text}"
        );
        assert!(text.contains("Connection: close\r\n"), "{text}");

        let mut ka = HttpConn::new(STA, HttpScheme::Http, Time::from_ps(100));
        let out1 = ka.feed(
            Time::from_ps(200),
            &table,
            b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        );
        assert!(!out1.close);
        assert_eq!(
            ka.deadline(),
            Some(Time::from_ps(200 + KEEPALIVE_TIMEOUT_PS))
        );
        let out2 = ka.on_timeout();
        assert!(out2.close);
        assert!(out2.bytes.is_empty());
        assert_eq!(ka.deadline(), None);

        // Near u64::MAX must not panic or wrap.
        let late = HttpConn::new(STA, HttpScheme::Http, Time::from_ps(u64::MAX));
        assert_eq!(late.deadline(), None);

        // Partial header chunks do not restart the header deadline; body chunks do.
        let mut drip = HttpConn::new(STA, HttpScheme::Http, Time::from_ps(100));
        assert!(
            !drip
                .feed(Time::from_ps(500), &table, b"POST /readings ")
                .close
        );
        assert_eq!(
            drip.deadline(),
            Some(Time::from_ps(100 + REQUEST_TIMEOUT_PS))
        );
        assert!(
            !drip
                .feed(Time::from_ps(1_000), &table, b"HTTP/1.1\r\n")
                .close
        );
        assert_eq!(
            drip.deadline(),
            Some(Time::from_ps(100 + REQUEST_TIMEOUT_PS))
        );
        assert!(
            !drip
                .feed(
                    Time::from_ps(2_000),
                    &table,
                    b"Host: plain.orbe.test\r\nContent-Length: 4\r\n\r\nab"
                )
                .close
        );
        assert_eq!(
            drip.deadline(),
            Some(Time::from_ps(2_000 + REQUEST_TIMEOUT_PS))
        );
        assert!(!drip.feed(Time::from_ps(3_000), &table, b"c").close);
        assert_eq!(
            drip.deadline(),
            Some(Time::from_ps(3_000 + REQUEST_TIMEOUT_PS))
        );
        assert!(!drip.feed(Time::from_ps(4_000), &table, b"d").close);
        assert_eq!(
            drip.deadline(),
            Some(Time::from_ps(4_000 + KEEPALIVE_TIMEOUT_PS))
        );
        assert!(!drip.feed(Time::from_ps(5_000), &table, b"GET /con").close);
        assert_eq!(
            drip.deadline(),
            Some(Time::from_ps(5_000 + REQUEST_TIMEOUT_PS))
        );
        assert!(!drip.feed(Time::from_ps(6_000), &table, b"fig").close);
        assert_eq!(
            drip.deadline(),
            Some(Time::from_ps(5_000 + REQUEST_TIMEOUT_PS))
        );
    }
}
