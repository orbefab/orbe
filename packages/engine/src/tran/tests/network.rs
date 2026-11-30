//! The netlist's `hosts` and `mqtt`, as a session sees them: a live publish, the logs, and the
//! warnings. A netlist with no `network` still writes no `traces/network.jsonl`.

use orbe_model::Time;
use orbe_model::air::{AirFrame, Channel, Rate};

use super::fixtures::open;
use crate::diagnostic::Diagnostic;
use crate::netlist::Netlist;
use crate::session::{BUDGET, MqttPublishReject, Session, State, Status};

const MS: u64 = 1_000_000_000;
const BSSID: [u8; 6] = [0x02, 0x6f, 0x72, 0x62, 0x65, 0x01];
const STA: [u8; 6] = [0x02, 0, 0, 0, 0, 0x42];
const ROUTER: [u8; 4] = [192, 168, 1, 1];
const LEASE: [u8; 4] = [192, 168, 1, 100];

fn circuit(stop_ms: u64, step_ms: u64, network: &str) -> Netlist {
    let json = format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": {stop}, "max_step_ps": {step}, "grid_ps": {step} }} }},
          "ground": "gnd",
          "nets": ["gnd", "vcc"],
          "parts": [
            {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }},
              "voltage": {{ "value": 5.0, "unit": "V" }} }},
            {{ "name": "r1", "kind": "resistor", "pins": {{ "a": "vcc", "b": "gnd" }},
              "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }}
          ]{network}
        }}"#,
        stop = stop_ms * MS,
        step = step_ms * MS,
    );
    crate::netlist::parse(json.as_bytes()).unwrap()
}

fn broker() -> String {
    r#", "network": { "ssid": "orbe", "bssid": "02:6f:72:62:65:01", "channel": 6,
        "mqtt": { "host": "mqtt.orbe.test", "retained": { "cmd/relay": "off" } } }"#
        .to_string()
}

fn rows(session: &Session) -> Vec<String> {
    session
        .network_rows()
        .iter()
        .map(|row| row.json())
        .collect()
}

/// What a run shows a caller: the network's rows, the topic, and what a later subscriber gets.
fn seen(session: &Session) -> (Vec<String>, Option<Vec<u8>>, Option<Vec<u8>>) {
    (
        rows(session),
        session.mqtt_topic("cmd/relay").map(<[u8]>::to_vec),
        session.mqtt_retained("cmd/relay").map(<[u8]>::to_vec),
    )
}

fn publish_at(session: &mut Session, at_ms: u64) {
    assert_eq!(
        session.advance_to(Time::from_ps(at_ms * MS)),
        Status::Running
    );
    session.mqtt_publish("cmd/relay", b"on").unwrap();
}

/// A publish between steps is at that time, for every way of stepping up to it and on past it,
/// including the copy a landing makes of the committed network.
#[test]
fn a_publish_between_steps_keeps_its_time_however_the_run_is_split() {
    let netlist = circuit(300, 10, &broker());
    let mut whole = open(&netlist, Vec::new(), BUDGET);
    publish_at(&mut whole, 15);
    assert_eq!(whole.advance_to(Time::from_ps(300 * MS)), Status::Stopped);
    let want = seen(&whole);
    let published = want
        .0
        .iter()
        .find(|row| row.contains("\"mqtt_pub\""))
        .unwrap();
    assert!(
        published.starts_with(r#"{"t_ps":15000000000,"event":"mqtt_pub","sta":null"#),
        "{published}"
    );
    assert_eq!(want.1.as_deref(), Some(&b"on"[..]));
    assert_eq!(want.2.as_deref(), Some(&b"off"[..]));
    assert!(whole.mqtt_clients().is_empty());
    assert!(
        whole
            .network_rows()
            .iter()
            .all(|row| !matches!(row.event, orbe_net::Event::MqttPub { sta: Some(_), .. })),
        "a publish before any client delivers nothing: {}",
        want.0.join("\n")
    );

    let mut chunks = open(&netlist, Vec::new(), BUDGET);
    for at in [1u64, 4, 9, 15] {
        assert_eq!(chunks.advance_to(Time::from_ps(at * MS)), Status::Running);
    }
    chunks.mqtt_publish("cmd/relay", b"on").unwrap();
    for at in [40u64, 100, 180, 300] {
        chunks.advance_to(Time::from_ps(at * MS));
    }
    assert_eq!(seen(&chunks), want, "in chunks");

    let mut landed = open(&netlist, Vec::new(), BUDGET);
    publish_at(&mut landed, 15);
    while let State::Running { next, .. } = &landed.state {
        let at = next.at;
        landed.advance_to(at);
    }
    assert_eq!(seen(&landed), want, "rewound at every landing");

    let mut diagnostics = Vec::new();
    let files = whole.outcome(&mut diagnostics).trace.unwrap().files();
    let log = String::from_utf8(
        files
            .into_iter()
            .find(|(name, _)| *name == "network.jsonl")
            .expect("network.jsonl")
            .1,
    )
    .unwrap();
    assert!(log.contains(published), "{log}");
    assert!(!log.contains("\"part\""), "{log}");
}

#[test]
fn a_publish_is_refused_without_a_broker_a_network_or_a_real_topic() {
    let mut quiet = open(
        &circuit(
            20,
            10,
            r#", "network": { "ssid": "orbe", "bssid": "02:6f:72:62:65:01", "channel": 6 }"#,
        ),
        Vec::new(),
        BUDGET,
    );
    assert_eq!(
        quiet.mqtt_publish("cmd/relay", b"on"),
        Err(MqttPublishReject::Broker(
            orbe_net::MqttPublishError::NotEnabled
        ))
    );
    assert!(quiet.http_log().is_empty());
    assert_eq!(quiet.http_count(), 0);
    assert!(quiet.mqtt_topics().is_none());
    quiet.advance_to(Time::from_ps(20 * MS));
    let mut diagnostics = Vec::new();
    let files = quiet.outcome(&mut diagnostics).trace.unwrap().files();
    assert!(files.iter().any(|(name, _)| *name == "network.jsonl"));

    let mut bare = open(&circuit(20, 10, ""), Vec::new(), BUDGET);
    assert_eq!(
        bare.mqtt_publish("cmd/relay", b"on"),
        Err(MqttPublishReject::NoNetwork)
    );
    bare.advance_to(Time::from_ps(20 * MS));
    let mut diagnostics = Vec::new();
    let files = bare.outcome(&mut diagnostics).trace.unwrap().files();
    assert!(files.iter().all(|(name, _)| *name != "network.jsonl"));

    let mut session = open(&circuit(20, 10, &broker()), Vec::new(), BUDGET);
    for topic in ["", "a/#", "a/+", "bad\0name"] {
        assert_eq!(
            session.mqtt_publish(topic, b"on"),
            Err(MqttPublishReject::Broker(
                orbe_net::MqttPublishError::InvalidTopic
            )),
            "{topic:?}"
        );
    }
    assert_eq!(session.mqtt_retained("cmd/relay"), Some(&b"off"[..]));
    session.advance_to(Time::from_ps(20 * MS));
    assert_eq!(
        session.mqtt_publish("cmd/relay", b"on"),
        Err(MqttPublishReject::Ended)
    );
}

fn refuse(network: &str) -> String {
    let json = format!(
        r#"{{"version":1,"seed":0,"analysis":{{"op":{{}}}},"ground":"gnd","nets":["gnd"],"parts":[{{"name":"r1","kind":"resistor","pins":{{"a":"gnd","b":"gnd"}},"resistance":{{"value":1000.0,"unit":"ohm"}},"ratings":{{"power":null}}}}],"network":{network}}}"#
    );
    let found = crate::netlist::parse(json.as_bytes()).expect_err(network);
    let Diagnostic::NetlistSyntax { path, detail, .. } = &found[0] else {
        panic!("{network}: {found:?}");
    };
    assert_eq!(path, "network", "{detail}");
    assert_eq!(found.len(), 1, "{found:?}");
    format!("schema mismatch at `network` ({detail})")
}

#[test]
fn a_network_field_out_of_its_rule_names_what_is_allowed() {
    let cases = [
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"clock.local":{"routes":{}}}}"#,
            "schema mismatch at `network` (`hosts` name `clock.local` is a `.local` name and mDNS is not served; use `.test` at line 1 column 316)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"mqtt":{"host":"broker.local"}}"#,
            "schema mismatch at `network` (`mqtt.host` name `broker.local` is a `.local` name and mDNS is not served; use `.test` at line 1 column 309)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"1bad":{"routes":{}}}}"#,
            "schema mismatch at `network` (`hosts` name `1bad` is not an RFC 1035 name; each label starts with a letter, then letters, digits or `-`, and ends with a letter or digit at line 1 column 309)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"Plain.test":{"routes":{}},"plain.test":{"routes":{}}}}"#,
            "schema mismatch at `network` (`hosts` names `Plain.test` and `plain.test` are the same host at line 1 column 342)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GOT /x":{}}}}}"#,
            "schema mismatch at `network` (`GOT /x` is not a route; a route is `METHOD /path` with method GET, POST, PUT, PATCH, DELETE or HEAD, and a path that starts with `/` and has no `?` at line 1 column 324)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET config":{}}}}}"#,
            "schema mismatch at `network` (`GET config` is not a route; a route is `METHOD /path` with method GET, POST, PUT, PATCH, DELETE or HEAD, and a path that starts with `/` and has no `?` at line 1 column 328)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET /a?b":{}}}}}"#,
            "schema mismatch at `network` (`GET /a?b` is not a route; a route is `METHOD /path` with method GET, POST, PUT, PATCH, DELETE or HEAD, and a path that starts with `/` and has no `?` at line 1 column 326)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET /ok":{"body":"a","json":1}}}}}"#,
            "schema mismatch at `network` (a route has `body` or `json`, not both at line 1 column 344)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET /ok":{"status":99}}}}}"#,
            "schema mismatch at `network` (`status` is 100 to 599 at line 1 column 336)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET /ok":{"status":600}}}}}"#,
            "schema mismatch at `network` (`status` is 100 to 599 at line 1 column 337)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"mqtt":{"host":"mqtt.test","retained":{"":"off"}}}"#,
            "schema mismatch at `network` (`` is not a retained topic; a retained topic is non-empty and has no `+` or `#` at line 1 column 328)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"mqtt":{"host":"mqtt.test","retained":{"cmd/#":"off"}}}"#,
            "schema mismatch at `network` (`cmd/#` is not a retained topic; a retained topic is non-empty and has no `+` or `#` at line 1 column 333)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"mqtt":{"host":"mqtt.test","retained":{"a/+":"off"}}}"#,
            "schema mismatch at `network` (`a/+` is not a retained topic; a retained topic is non-empty and has no `+` or `#` at line 1 column 331)",
        ),
    ];
    for (network, message) in cases {
        assert_eq!(refuse(network), message);
    }
}

#[test]
fn a_host_and_a_broker_in_the_netlist_resolve_and_keep_an_empty_body() {
    let network = r#", "network": {
        "ssid": "orbe", "bssid": "02:6f:72:62:65:01", "channel": 6,
        "hosts": {
            "Plain.Orbe.Test": {"routes": {"GET /config": {"json": {"interval_s": 5}}}},
            "api.orbe.test": {"tls": true, "routes": {"POST /readings": {"status": 201, "body": "ok"}}}
        },
        "mqtt": {"host": "mqtt.orbe.test", "retained": {"cmd/relay": "off", "empty": ""}}
    }"#;
    let netlist = circuit(1, 1, network);
    let config = netlist.network().unwrap();
    assert!(!config.http_hosts().get("plain.orbe.test").unwrap().is_tls());
    assert!(config.http_hosts().get("api.orbe.test").unwrap().is_tls());
    let mqtt = config.mqtt_config().unwrap();
    assert_eq!(mqtt.host.as_deref(), Some("mqtt.orbe.test"));
    assert_eq!(mqtt.port, 1883);
    assert_eq!(
        mqtt.retained.get("cmd/relay").map(Vec::as_slice),
        Some(&b"off"[..])
    );
    assert_eq!(
        mqtt.retained.get("empty").map(Vec::as_slice),
        Some(&b""[..])
    );
}

fn management(subtype: u8, body: &[u8]) -> Vec<u8> {
    let mut frame = vec![subtype << 4, 0, 0x3a, 0x01];
    frame.extend(BSSID);
    frame.extend(STA);
    frame.extend(BSSID);
    frame.extend([0, 0]);
    frame.extend(body);
    frame
}

fn to_ds(msdu: &[u8]) -> Vec<u8> {
    let mut frame = vec![0x08, 0x01, 0x3a, 0x01];
    frame.extend(BSSID);
    frame.extend(STA);
    frame.extend(BSSID);
    frame.extend([0x10, 0]);
    frame.extend(msdu);
    frame
}

fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = data
        .chunks(2)
        .map(|word| u32::from(word[0]) << 8 | u32::from(*word.get(1).unwrap_or(&0)))
        .sum();
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn tcp(sport: u16, seq: u32, ack: u32, flags: u8, payload: &[u8]) -> Vec<u8> {
    let mut segment = Vec::new();
    segment.extend(sport.to_be_bytes());
    segment.extend(80u16.to_be_bytes());
    segment.extend(seq.to_be_bytes());
    segment.extend(ack.to_be_bytes());
    segment.push(5 << 4);
    segment.push(flags);
    segment.extend(5760u16.to_be_bytes());
    segment.extend([0, 0, 0, 0]);
    segment.extend(payload);
    let mut pseudo = LEASE.to_vec();
    pseudo.extend(ROUTER);
    pseudo.extend([0, 6]);
    pseudo.extend((segment.len() as u16).to_be_bytes());
    pseudo.extend(&segment);
    let sum = checksum(&pseudo);
    segment[16..18].copy_from_slice(&sum.to_be_bytes());
    let mut header = vec![0x45, 0];
    header.extend(((20 + segment.len()) as u16).to_be_bytes());
    header.extend([0x12, 0x34, 0, 0, 255, 6, 0, 0]);
    header.extend(LEASE);
    header.extend(ROUTER);
    let sum = checksum(&header);
    header[10..12].copy_from_slice(&sum.to_be_bytes());
    let mut msdu = vec![0xaa, 0xaa, 0x03, 0, 0, 0, 0x08, 0x00];
    msdu.extend(header);
    msdu.extend(segment);
    to_ds(&msdu)
}

struct Seg {
    end: Time,
    seq: u32,
    flags: u8,
    payload: Vec<u8>,
}

fn segments(session: &Session, sport: u16) -> Vec<Seg> {
    let mut out = Vec::new();
    for (_, frame) in session.actives.aired() {
        let mpdu = frame.mpdu.as_ref();
        if mpdu.len() < 24 + 28 || mpdu[4..10] != STA || (mpdu[0] >> 2) & 3 != 2 {
            continue;
        }
        let msdu = &mpdu[24..];
        if msdu.len() < 28 || msdu[..8] != [0xaa, 0xaa, 0x03, 0, 0, 0, 0x08, 0x00] || msdu[17] != 6
        {
            continue;
        }
        let ihl = usize::from(msdu[8] & 0x0f) * 4;
        let tcp = &msdu[8 + ihl..];
        if tcp.len() < 20 {
            continue;
        }
        let dport = u16::from_be_bytes([tcp[2], tcp[3]]);
        if dport != sport {
            continue;
        }
        let header = usize::from(tcp[12] >> 4) * 4;
        if out.iter().any(|seg: &Seg| seg.end == frame.end) {
            continue;
        }
        out.push(Seg {
            end: frame.end,
            seq: u32::from_be_bytes([tcp[4], tcp[5], tcp[6], tcp[7]]),
            flags: tcp[13],
            payload: tcp.get(header..).unwrap_or(&[]).to_vec(),
        });
    }
    out
}

fn hear(session: &mut Session, at_ms: u64, mpdu: Vec<u8>) {
    let at = Time::from_ps(at_ms * MS);
    assert_eq!(session.advance_to(at), Status::Running, "{at_ms}");
    let airtime = Rate::Dsss1.airtime(mpdu.len() + 4);
    let frame = AirFrame {
        start: Time::from_ps(at.as_ps().saturating_sub(airtime)),
        end: at,
        channel: Channel::new(6).unwrap(),
        rate: Rate::Dsss1,
        mpdu: mpdu.into(),
    };
    session
        .with_network(|net, now| {
            net.hear(now, &frame, crate::air::SIGNAL);
        })
        .expect("network");
}

/// Three requests for one missing route warn once. Another path, another method and a 405 each
/// warn again.
#[test]
fn an_unmatched_route_warns_once_per_method_host_and_path() {
    let network = r#", "network": { "ssid": "orbe", "bssid": "02:6f:72:62:65:01", "channel": 6,
        "hosts": { "app.test": { "routes": { "POST /only": { "status": 204 } } } } }"#;
    let mut session = open(&circuit(250, 1, network), Vec::new(), BUDGET);
    hear(&mut session, 120, management(11, &[0, 0, 1, 0, 0, 0]));
    let mut body = vec![0x31, 0x04, 0x0a, 0x00, 0, 4];
    body.extend(b"orbe");
    let rates = [0x82u8, 0x84, 0x8b, 0x96, 0x24, 0x30, 0x48, 0x6c];
    body.extend([1, rates.len() as u8]);
    body.extend(rates);
    hear(&mut session, 122, management(0, &body));
    assert_eq!(session.advance_to(Time::from_ps(124 * MS)), Status::Running);
    assert!(
        session
            .network_rows()
            .iter()
            .any(|row| { matches!(row.event, orbe_net::Event::Assoc { status: 0, .. }) }),
        "the station did not associate: {:?}",
        rows(&session)
    );

    let sport = 40000u16;
    let isn = 0x2000_0000u32;
    hear(&mut session, 126, tcp(sport, isn, 0, 0x02, &[]));
    assert_eq!(session.advance_to(Time::from_ps(130 * MS)), Status::Running);
    let syn = segments(&session, sport)
        .into_iter()
        .find(|seg| seg.flags & 0x12 == 0x12)
        .unwrap_or_else(|| panic!("no SYN-ACK in {:?}", session.actives.aired().len()));
    let mut cli = isn.wrapping_add(1);
    let mut srv = syn.seq.wrapping_add(1);
    hear(&mut session, 132, tcp(sport, cli, srv, 0x10, &[]));

    let request = |method: &str, path: &str| {
        format!("{method} {path} HTTP/1.1\r\nHost: app.test\r\nContent-Length: 0\r\n\r\n")
            .into_bytes()
    };
    let mut at = 136u64;
    for (method, path) in [
        ("GET", "/missing"),
        ("GET", "/missing"),
        ("GET", "/missing"),
        ("GET", "/other"),
        ("POST", "/missing"),
        ("GET", "/only"),
    ] {
        let bytes = request(method, path);
        hear(&mut session, at, tcp(sport, cli, srv, 0x18, &bytes));
        cli = cli.wrapping_add(bytes.len() as u32);
        at += 4;
        assert_eq!(session.advance_to(Time::from_ps(at * MS)), Status::Running);
        at += 2;
        if let Some(seg) = segments(&session, sport)
            .into_iter()
            .rfind(|seg| seg.seq == srv && !seg.payload.is_empty())
        {
            srv = srv.wrapping_add(seg.payload.len() as u32);
        }
    }
    assert_eq!(session.advance_to(Time::from_ps(220 * MS)), Status::Running);

    let logged: Vec<_> = session
        .http_log()
        .iter()
        .map(|row| (row.method.as_str(), row.path.as_str(), row.status))
        .collect();
    assert_eq!(
        logged,
        [
            ("GET", "/missing", 404),
            ("GET", "/missing", 404),
            ("GET", "/missing", 404),
            ("GET", "/other", 404),
            ("POST", "/missing", 404),
            ("GET", "/only", 405),
        ],
        "http log {logged:?}"
    );
    assert_eq!(session.http_count(), 6);
    assert_eq!(session.http_last().map(|row| row.status), Some(405));
    assert_eq!(session.http_last_body(), Some(&[][..]));
    let warned: Vec<_> = session
        .diagnostics()
        .into_iter()
        .map(|d| match d {
            Diagnostic::NetworkHttp {
                method,
                host,
                path,
                status,
                ..
            } => (method, host, path, status),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        warned,
        [
            ("GET".into(), "app.test".into(), "/missing".into(), 404),
            ("GET".into(), "app.test".into(), "/other".into(), 404),
            ("POST".into(), "app.test".into(), "/missing".into(), 404),
            ("GET".into(), "app.test".into(), "/only".into(), 405),
        ]
    );
}
