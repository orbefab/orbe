//! The scene's network as a live session sees it: a line of text for each thing the network
//! did, each board's link, and the `get`, `set` and conditions that read or drive them.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::net::Ipv4Addr;

use orbe_engine::{MqttPublishReject, NetworkReject, Session};
use orbe_net::{By, Event, MqttDisconnReason, Row};
use orbe_scene::{NetworkMap, RefMap};
use serde_json::{Value, json};

use super::{Open, Outcome, fail, t};
use crate::reply::{Change, Code, Data, Error, Reading};

/// What the session has read of the network so far.
#[derive(Clone, Debug, Default)]
pub(super) struct Log {
    /// Rows read from the engine.
    read: u64,
    /// Each line, with the time of its row, in order.
    lines: Vec<(u64, String)>,
    state: Links,
}

/// Each board's link and whether the access point is up, as the rows read so far leave them.
#[derive(Clone, Debug, Default)]
struct Links {
    up: bool,
    stations: BTreeMap<[u8; 6], Link>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Link {
    associated: bool,
    keyed: bool,
    ip: Option<Ipv4Addr>,
}

impl Link {
    fn connected(&self) -> bool {
        self.associated && self.keyed && self.ip.is_some()
    }
}

/// How the network's rows name things: each station by its scene part, the access point by
/// its scene name. The engine names a station by the MAC its chip sends from, which a sketch
/// can change, so [`Names::current`] takes its names again.
#[derive(Clone)]
pub(super) struct Names {
    stations: BTreeMap<[u8; 6], String>,
    /// Each board on the air, by its scene part, with the MAC it is on the air as.
    boards: BTreeMap<String, [u8; 6]>,
    /// Each chip's engine name and its board's scene part.
    chips: BTreeMap<String, String>,
    ap: String,
    secured: bool,
    /// The engine's [`Session::stations_named`] these names were taken at.
    named: u64,
}

impl Names {
    pub(super) fn new(engine: &Session, refs: &RefMap) -> Names {
        let mut chips = BTreeMap::new();
        for (_, engine_name) in engine.stations() {
            if let Some(path) = scene_part(refs, engine_name) {
                chips.insert(engine_name.to_string(), path);
            }
        }
        let ap = refs.network.as_ref().and_then(|n| n.ap.as_ref());
        Names {
            stations: BTreeMap::new(),
            boards: BTreeMap::new(),
            chips,
            ap: ap.map_or("ap".to_string(), |ap| ap.name.clone()),
            secured: ap.is_some_and(|ap| ap.secured),
            named: 0,
        }
        .current(engine)
    }

    /// These names, with each station named as the engine names it now.
    pub(super) fn current(&self, engine: &Session) -> Names {
        let mut names = self.clone();
        names.named = engine.stations_named();
        names.stations.clear();
        names.boards.clear();
        for (mac, engine_name) in engine.stations() {
            if let Some(path) = self.chips.get(engine_name) {
                names.stations.insert(mac, path.clone());
            }
        }
        for (engine_name, path) in &self.chips {
            if let Some(mac) = engine.station_mac(engine_name) {
                names.boards.insert(path.clone(), mac);
            }
        }
        names
    }

    fn station(&self, mac: orbe_net::Mac) -> String {
        self.stations
            .get(&mac.0)
            .cloned()
            .unwrap_or_else(|| mac.to_string())
    }

    /// The MAC the chip `engine` names is on the air as.
    pub(super) fn mac_of(&self, engine: &Session, engine_name: &str) -> Option<[u8; 6]> {
        engine.station_mac(engine_name)
    }
}

/// The scene's top-level part whose subtree holds the engine part `engine_name`.
fn scene_part(refs: &RefMap, engine_name: &str) -> Option<String> {
    refs.parts
        .iter()
        .find(|(_, part)| part.engine.iter().any(|e| e.name == engine_name))
        .map(|(path, _)| path.split('.').next().unwrap_or(path).to_string())
}

impl Log {
    pub(super) fn new(map: Option<&NetworkMap>) -> Log {
        Log {
            state: Links {
                up: map.and_then(|n| n.ap.as_ref()).is_some_and(|ap| ap.up),
                stations: BTreeMap::new(),
            },
            ..Log::default()
        }
    }

    /// Reads the rows the engine made since the last call, keeps a line for each that has
    /// one, and returns those lines as changes.
    pub(super) fn drain(&mut self, engine: &mut Session, names: &Names) -> Vec<Change> {
        let Some((rows, next)) = engine.network_since(self.read) else {
            return Vec::new();
        };
        let mut changes = Vec::new();
        for row in rows {
            self.state.apply(row, names);
            if let Some(text) = line(row, names) {
                let at_ps = row.at.as_ps();
                self.lines.push((at_ps, text.clone()));
                changes.push(Change::Network { at_ps, text });
            }
        }
        self.read = next;
        engine.forget_network(next);
        changes
    }

    /// The links as they stand, with the rows the engine made since the last drain.
    fn links(&self, engine: &Session, names: &Names) -> Links {
        let mut state = self.state.clone();
        for row in self.pending(engine) {
            state.apply(row, names);
        }
        state
    }

    fn pending<'s>(&self, engine: &'s Session) -> &'s [Row] {
        engine
            .network_since(self.read)
            .map_or(&[], |(rows, _)| rows)
    }

    /// Every line so far, with the ones the engine made since the last drain.
    fn all_lines(&self, engine: &Session, names: &Names) -> Vec<String> {
        let mut lines: Vec<String> = self.lines.iter().map(|(_, l)| l.clone()).collect();
        lines.extend(
            self.pending(engine)
                .iter()
                .filter_map(|row| line(row, names)),
        );
        lines
    }
}

impl Links {
    fn apply(&mut self, row: &Row, names: &Names) {
        match &row.event {
            Event::Up => self.up = true,
            Event::Down => {
                self.up = false;
                self.stations.clear();
            }
            Event::Assoc {
                sta,
                status: 0,
                aid: Some(_),
            } => {
                let link = self.stations.entry(sta.0).or_default();
                link.associated = true;
                link.keyed = !names.secured;
            }
            Event::Handshake { sta } => self.stations.entry(sta.0).or_default().keyed = true,
            Event::DhcpAck { sta, ip } => self.stations.entry(sta.0).or_default().ip = Some(*ip),
            Event::Deauth { sta, .. } | Event::Disassoc { sta, .. } => {
                if sta.0 == [0xff; 6] {
                    self.stations.clear();
                } else {
                    self.stations.remove(&sta.0);
                }
            }
            _ => {}
        }
    }
}

/// The line `step` lists and `network contains` searches for a row, or `None` for a row too
/// frequent or too low-level to list, such as a doze, a wake or a lost frame.
fn line(row: &Row, names: &Names) -> Option<String> {
    let ap = &names.ap;
    let who = |sta: &orbe_net::Mac| names.station(*sta);
    Some(match &row.event {
        Event::Up => format!("{ap} up"),
        Event::Down => format!("{ap} down"),
        Event::Assoc {
            sta,
            status: 0,
            aid: Some(_),
        } if !names.secured => format!("{} joined {ap}", who(sta)),
        Event::Assoc { sta, status, .. } if *status != 0 => {
            format!("{} refused by {ap} status {status}", who(sta))
        }
        Event::Handshake { sta } => format!("{} joined {ap}", who(sta)),
        Event::Deauth { sta, reason, by } | Event::Disassoc { sta, reason, by } => {
            let station = if sta.0 == [0xff; 6] {
                "every station".to_string()
            } else {
                who(sta)
            };
            match by {
                By::Ap => format!("{ap} dropped {station} reason {reason}"),
                By::Station => format!("{station} left {ap} reason {reason}"),
            }
        }
        Event::DhcpAck { sta, ip } => format!("dhcp {} {ip}", who(sta)),
        Event::DhcpNak { sta, ip } => format!("dhcp {} refused {ip}", who(sta)),
        Event::Dns {
            sta,
            name,
            answer: Some(answer),
        } => format!("dns {} {name} {answer}", who(sta)),
        Event::Dns { .. } => return None,
        Event::NxDomain { sta, name } => format!("dns {} {name} unknown", who(sta)),
        Event::Sntp { sta, utc_ms } => format!("sntp {} {}", who(sta), utc(*utc_ms / 1000)),
        Event::Http {
            sta,
            scheme,
            method,
            host,
            path,
            status,
            ..
        } => format!(
            "http {} {method} {}://{host}{path} {status}",
            who(sta),
            scheme.as_str()
        ),
        Event::TlsAlert {
            sta,
            host,
            by,
            alert,
            ..
        } => {
            let name = alert.name().map_or(alert.0.to_string(), str::to_string);
            match by {
                By::Station => format!("tls {} sent alert {name} for {host}", who(sta)),
                By::Ap => format!("tls router sent {} alert {name} for {host}", who(sta)),
            }
        }
        Event::MqttConn { sta, client_id } => {
            format!("mqtt {} connected as {client_id}", who(sta))
        }
        Event::MqttSub { sta, topic } => format!("mqtt {} sub {topic}", who(sta)),
        Event::MqttUnsub { sta, topic } => format!("mqtt {} unsub {topic}", who(sta)),
        Event::MqttPub {
            sta,
            topic,
            payload,
            retain,
            ..
        } => {
            let mut line = format!(
                "mqtt {} pub {topic}",
                sta.as_ref().map_or("broker".to_string(), who)
            );
            if !payload.is_empty() {
                let _ = write!(line, " {}", payload_text(payload));
            }
            if *retain {
                line.push_str(" (retained)");
            }
            line
        }
        Event::MqttDisconn { sta, reason } => {
            format!("mqtt {} disconnected {}", who(sta), mqtt_reason(*reason))
        }
        Event::Auth { .. }
        | Event::Assoc { .. }
        | Event::AddbaDeclined { .. }
        | Event::Doze { .. }
        | Event::Wake { .. }
        | Event::Lost { .. }
        | Event::Dropped { .. }
        | Event::MqttPing { .. } => return None,
    })
}

fn mqtt_reason(reason: MqttDisconnReason) -> &'static str {
    match reason {
        MqttDisconnReason::Disconnect => "disconnect",
        MqttDisconnReason::TcpClose => "tcp_close",
        MqttDisconnReason::ProtocolError => "protocol_error",
        MqttDisconnReason::PacketTooLarge => "packet_too_large",
        MqttDisconnReason::KeepAliveTimeout => "keep_alive_timeout",
        MqttDisconnReason::Takeover => "takeover",
    }
}

/// A payload as text, with each control character as a `\u{..}` escape.
/// A topic's payload as `get` prints it, the text itself or `(none)`, and as JSON, a string or
/// `null`.
fn shown_payload(payload: Option<&[u8]>) -> (String, Value) {
    match payload.map(payload_text) {
        Some(text) => (text.clone(), json!(text)),
        None => ("(none)".to_string(), Value::Null),
    }
}

fn payload_text(payload: &[u8]) -> String {
    String::from_utf8_lossy(payload)
        .chars()
        .map(|c| {
            if c.is_control() {
                c.escape_unicode().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// Seconds from 1970-01-01T00:00:00Z as `2026-03-14T09:26:05Z`.
pub(super) fn utc(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn no_network() -> Error {
    Error::new(
        Code::NoReading,
        "the scene has no `network`",
        "add `network` to scene.jsonc with \"format\": 2; `orbe skills get wifi` shows how",
    )
}

const PATHS: &str = "network, network.time, network.aps.<name>, network.aps.<name>.up, network.aps.<name>.rssi, network.aps.<name>.ssid, network.aps.<name>.channel, network.http, network.http.count, network.http.last, network.http.last.body, network.mqtt, network.mqtt <topic>, network.mqtt.retained <topic>";

impl Open {
    fn network_map(&self) -> Result<&NetworkMap, Error> {
        self.refs.network.as_ref().ok_or_else(no_network)
    }

    /// Reads the network's lines and links since the last call, as changes.
    pub(super) fn drain_network(&mut self) -> Vec<Change> {
        if self.network_names.named != self.engine.stations_named() {
            self.network_names = self.network_names.current(&self.engine);
        }
        self.network.drain(&mut self.engine, &self.network_names)
    }

    /// The network's names as the engine gives them now.
    fn names(&self) -> std::borrow::Cow<'_, Names> {
        if self.network_names.named == self.engine.stations_named() {
            std::borrow::Cow::Borrowed(&self.network_names)
        } else {
            std::borrow::Cow::Owned(self.network_names.current(&self.engine))
        }
    }

    /// Whether every condition's line is in the network's log: `network contains`.
    pub(super) fn network_contains(&self, needle: &str) -> (bool, String) {
        let lines = self.network.all_lines(&self.engine, &self.names());
        match lines.iter().find(|line| line.contains(needle)) {
            Some(line) => (true, format!("network {line:?}")),
            None => (
                false,
                match lines.last() {
                    Some(last) => format!(
                        "no network line contains it; {} lines, the last {last:?}",
                        lines.len()
                    ),
                    None => "the network has done nothing yet".to_string(),
                },
            ),
        }
    }

    /// The board with MAC `mac`'s link now: connected, its address, and the signal.
    pub(super) fn wifi(&self, mac: Option<[u8; 6]>) -> Reading {
        let names = self.names();
        let links = self.network.links(&self.engine, &names);
        let link = mac.and_then(|mac| links.stations.get(&mac)).copied();
        match link {
            Some(link) if link.connected() => Reading::Wifi {
                connected: true,
                ap: Some(names.ap.clone()),
                ip: link.ip.map(|ip| ip.to_string()),
                rssi: self.engine.network_rssi(),
            },
            _ => Reading::Wifi {
                connected: false,
                ap: None,
                ip: None,
                rssi: None,
            },
        }
    }

    /// The board's address, `None` while it holds no lease.
    pub(super) fn wifi_ip(&self, mac: Option<[u8; 6]>) -> Option<String> {
        let links = self.network.links(&self.engine, &self.names());
        let link = mac.and_then(|mac| links.stations.get(&mac))?;
        link.ip.filter(|_| link.associated).map(|ip| ip.to_string())
    }

    pub(super) fn mac_of(&self, engine_name: &str) -> Option<[u8; 6]> {
        self.network_names.mac_of(&self.engine, engine_name)
    }

    /// `get network` and the paths below it.
    pub(super) fn get_network(&self, path: &str, topic: Option<&str>) -> Outcome {
        let map = self.network_map().map_err(fail)?;
        let read = |text: String, value: Value| {
            Ok(Data::Network {
                path: path.to_string(),
                text,
                value,
            })
        };
        let now_s = self.engine.now().as_ps() / 1_000_000_000_000;
        let net_names = self.names();
        let links = self.network.links(&self.engine, &net_names);
        let rest = path.strip_prefix("network").unwrap_or(path);
        let segs: Vec<&str> = rest.split('.').skip(1).collect();
        let requests = self.engine.http_log();
        let request = |record: &orbe_net::HttpRecord| {
            format!(
                "{} {}://{}{} {} {}",
                record.method,
                record.scheme.as_str(),
                record.host,
                record.path,
                record.status,
                record.body_text()
            )
        };
        let request_json = |record: &orbe_net::HttpRecord| {
            json!({
                "t_ps": record.at.as_ps(),
                "method": record.method,
                "url": format!("{}://{}{}", record.scheme.as_str(), record.host, record.path),
                "status": record.status,
                "body": record.body_text(),
            })
        };
        match (segs.as_slice(), topic) {
            ([], None) => {
                let mut text = format!(
                    "t={} {}",
                    t(self.engine.now().as_ps()),
                    utc(map.epoch_s + now_s)
                );
                if let Some(ap) = &map.ap {
                    let _ = write!(
                        text,
                        "; {} {:?} {} ch {} {} dBm",
                        ap.name,
                        ap.ssid,
                        if links.up { "up" } else { "down" },
                        ap.channel,
                        self.engine.network_rssi().unwrap_or(ap.rssi)
                    );
                } else {
                    text.push_str("; no access point");
                }
                let mut boards = Vec::new();
                for (name, mac) in &net_names.boards {
                    let state = match links.stations.get(mac) {
                        Some(link) if link.connected() => {
                            link.ip.map_or("connected".to_string(), |ip| ip.to_string())
                        }
                        _ => "disconnected".to_string(),
                    };
                    let _ = write!(text, "; {name} {state}");
                    boards.push(json!({ "part": name, "state": state }));
                }
                read(
                    text,
                    json!({
                        "time": utc(map.epoch_s + now_s),
                        "ap": map.ap.as_ref().map(|ap| json!({
                            "name": ap.name,
                            "ssid": ap.ssid,
                            "up": links.up,
                            "channel": ap.channel,
                            "rssi_dbm": self.engine.network_rssi().unwrap_or(ap.rssi),
                        })),
                        "boards": boards,
                    }),
                )
            }
            (["time"], None) => {
                let time = utc(map.epoch_s + now_s);
                read(time.clone(), json!(time))
            }
            (["aps", name, rest @ ..], None) => {
                let ap = map
                    .ap
                    .as_ref()
                    .filter(|ap| ap.name == *name)
                    .ok_or_else(|| fail(self.no_ap(name)))?;
                let rssi = self.engine.network_rssi().unwrap_or(ap.rssi);
                match rest {
                    [] => read(
                        format!(
                            "{} {:?} {} ch {} {rssi} dBm",
                            ap.name,
                            ap.ssid,
                            if links.up { "up" } else { "down" },
                            ap.channel
                        ),
                        json!({ "ssid": ap.ssid, "up": links.up, "channel": ap.channel, "rssi_dbm": rssi }),
                    ),
                    ["up"] => read(links.up.to_string(), json!(links.up)),
                    ["rssi"] => read(rssi.to_string(), json!(rssi)),
                    ["ssid"] => read(ap.ssid.clone(), json!(ap.ssid)),
                    ["channel"] => read(ap.channel.to_string(), json!(ap.channel)),
                    _ => Err(fail(unknown_path(path))),
                }
            }
            (["http"], None) => {
                let text = if requests.is_empty() {
                    "(none)".to_string()
                } else {
                    (requests.iter().enumerate())
                        .map(|(i, record)| format!("{} {}", i + 1, request(record)))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                read(text, requests.iter().map(request_json).collect())
            }
            (["http", "count"], None) => read(requests.len().to_string(), json!(requests.len())),
            (["http", "last"], None) => match requests.last() {
                Some(record) => read(request(record), request_json(record)),
                None => read("(none)".to_string(), Value::Null),
            },
            (["http", "last", "body"], None) => match requests.last() {
                Some(record) => {
                    let body = record.body_text().to_string();
                    read(body.clone(), json!(body))
                }
                None => read("(none)".to_string(), Value::Null),
            },
            (["mqtt"], None) => {
                let Some(host) = &map.mqtt else {
                    return Err(fail(no_broker()));
                };
                let clients = self.engine.mqtt_clients();
                let mut text = format!("broker {host}");
                let names: Vec<String> = clients
                    .iter()
                    .map(|c| format!("{} as {}", net_names.station(c.sta), c.client_id))
                    .collect();
                let _ = write!(
                    text,
                    "; clients: {}",
                    if names.is_empty() {
                        "none".to_string()
                    } else {
                        names.join(", ")
                    }
                );
                let topics = self.engine.mqtt_topics().cloned().unwrap_or_default();
                let shown: Vec<String> = (topics.iter())
                    .map(|(topic, payload)| format!("{topic} {:?}", payload_text(payload)))
                    .collect();
                let _ = write!(
                    text,
                    "; topics: {}",
                    if shown.is_empty() {
                        "none".to_string()
                    } else {
                        shown.join(", ")
                    }
                );
                read(
                    text,
                    json!({
                        "host": host,
                        "clients": clients.iter().map(|c| json!({
                            "part": net_names.station(c.sta),
                            "client_id": c.client_id,
                            "subscriptions": c.subscriptions.iter().map(|(t, _)| t).collect::<Vec<_>>(),
                        })).collect::<Vec<_>>(),
                        "topics": topics.iter().map(|(t, p)| (t.clone(), json!(payload_text(p)))).collect::<serde_json::Map<_, _>>(),
                    }),
                )
            }
            (["mqtt"], Some(topic)) => {
                if map.mqtt.is_none() {
                    return Err(fail(no_broker()));
                }
                let (text, value) = shown_payload(self.engine.mqtt_topic(topic));
                read(text, value)
            }
            (["mqtt", "retained"], Some(topic)) => {
                if map.mqtt.is_none() {
                    return Err(fail(no_broker()));
                }
                let (text, value) = shown_payload(self.engine.mqtt_retained(topic));
                read(text, value)
            }
            _ => Err(fail(unknown_path(path))),
        }
    }

    /// The latest payload on `topic`, as text.
    pub(super) fn mqtt_payload(&self, topic: &str) -> Option<String> {
        self.engine.mqtt_topic(topic).map(payload_text)
    }

    fn no_ap(&self, name: &str) -> Error {
        let names: Vec<&str> = self
            .refs
            .network
            .iter()
            .filter_map(|n| n.ap.as_ref())
            .map(|ap| ap.name.as_str())
            .collect();
        let hint = orbe_scene::did_you_mean(name, names.iter().copied(), "");
        Error::new(
            Code::UnknownRef,
            format!("the network has no access point `{name}`"),
            match names.as_slice() {
                [] => "the scene's `network` has no access point".to_string(),
                _ => format!("{hint}the access points are {}", names.join(", ")),
            },
        )
    }

    /// `set network.aps.<name>.up` or `.rssi`.
    pub(super) fn set_network(&mut self, path: &str, value: &str) -> Outcome {
        let map = self.network_map().map_err(fail)?.clone();
        let segs: Vec<&str> = path.split('.').collect();
        let fixed = |what: &str| {
            Error::new(
                Code::NotSettable,
                format!("`{what}` is fixed for the run"),
                "change it in scene.jsonc and `open` again; `up` and `rssi` change live",
            )
        };
        let (name, key) = match segs.as_slice() {
            ["network", "aps", name, key] => (*name, *key),
            ["network", "time"] => return Err(fail(fixed(path))),
            _ => {
                return Err(fail(Error::new(
                    Code::Usage,
                    format!("`{path}` is not a network setting"),
                    "set `network.aps.<name>.up` or `network.aps.<name>.rssi`, or publish with `set network.mqtt.publish <topic> <payload>` or `set network.mqtt.retain <topic> <payload>`",
                )));
            }
        };
        if map.ap.as_ref().is_none_or(|ap| ap.name != name) {
            return Err(fail(self.no_ap(name)));
        }
        let applied = match key {
            "up" => {
                let up = match value {
                    "true" => true,
                    "false" => false,
                    _ => {
                        return Err(fail(Error::new(
                            Code::Value,
                            format!("`{value}` is not true or false"),
                            format!("write `set {path} false` or `set {path} true`"),
                        )));
                    }
                };
                self.engine.set_network_up(up)
            }
            "rssi" => {
                let Some(dbm) = value
                    .parse::<i8>()
                    .ok()
                    .filter(|d| (-100..=-20).contains(d))
                else {
                    return Err(fail(Error::new(
                        Code::Value,
                        format!("`{value}` is not a signal from -100 to -20 dBm"),
                        format!("write a whole number of dBm, such as `set {path} -80`"),
                    )));
                };
                self.engine.set_network_rssi(dbm)
            }
            "ssid" | "password" | "channel" => return Err(fail(fixed(path))),
            _ => {
                return Err(fail(Error::new(
                    Code::UnknownRef,
                    format!("an access point has no `{key}`"),
                    "its live keys are up and rssi",
                )));
            }
        };
        applied.map_err(|reject| fail(network_reject(reject)))?;
        Ok(Data::SetNetwork {
            path: path.to_string(),
            value: value.to_string(),
            at_ps: self.engine.now().as_ps(),
        })
    }

    /// `set network.mqtt.publish <topic> <payload>`, or `set network.mqtt.retain <topic>
    /// <payload>` with `retain`.
    pub(super) fn publish(&mut self, topic: &str, payload: &str, retain: bool) -> Outcome {
        let map = self.network_map().map_err(fail)?;
        if map.mqtt.is_none() {
            return Err(fail(no_broker()));
        }
        self.engine
            .mqtt_publish(topic, payload.as_bytes(), retain)
            .map_err(|reject| {
                fail(match reject {
                    MqttPublishReject::Ended => network_reject(NetworkReject::Ended),
                    MqttPublishReject::NoNetwork => no_network(),
                    MqttPublishReject::Broker(error) => Error::new(
                        Code::Value,
                        format!("the broker refused the publish: {error:?}"),
                        "a topic is 1 to 65,535 bytes and has no `+`, `#` or NUL",
                    ),
                })
            })?;
        Ok(Data::Published {
            topic: topic.to_string(),
            payload: payload.to_string(),
            retain,
            at_ps: self.engine.now().as_ps(),
        })
    }
}

fn network_reject(reject: NetworkReject) -> Error {
    match reject {
        NetworkReject::Ended => Error::new(
            Code::Ended,
            "the session has ended",
            "run `open` to start again",
        ),
        NetworkReject::NoNetwork => no_network(),
        NetworkReject::Rssi => Error::new(
            Code::Value,
            "the signal is -100 to -20 dBm",
            "write a whole number of dBm, such as -80",
        ),
    }
}

fn no_broker() -> Error {
    Error::new(
        Code::NoReading,
        "the scene's network has no MQTT broker",
        "add `mqtt` with a `host` to the scene's `network`",
    )
}

fn unknown_path(path: &str) -> Error {
    Error::new(
        Code::UnknownRef,
        format!("`{path}` is not a network path"),
        format!("read one of {PATHS}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_reads_back_the_scene_time() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(1_773_480_365), "2026-03-14T09:26:05Z");
        assert_eq!(utc(1_709_251_199), "2024-02-29T23:59:59Z");
    }
}
