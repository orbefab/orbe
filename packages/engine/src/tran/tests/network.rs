//! The netlist's `hosts` and `mqtt`, as a session sees them: a live publish, the logs, and the
//! warnings. A netlist with no `network` still writes no `traces/network.jsonl`.

use orbe_model::Time;
use orbe_model::air::{AirFrame, Channel, Rate};

use super::fixtures::open;
use crate::diagnostic::Diagnostic;
use crate::finite::Finite;
use crate::netlist::Netlist;
use crate::session::{
    BUDGET, MqttPublishReject, NetworkReject, Planned, Session, State, Status, WorldChange,
};
use crate::world::Quantity;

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
    session.mqtt_publish("cmd/relay", b"on", false).unwrap();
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

    let mut chunks = open(&netlist, Vec::new(), BUDGET);
    for at in [1u64, 4, 9, 15] {
        assert_eq!(chunks.advance_to(Time::from_ps(at * MS)), Status::Running);
    }
    chunks.mqtt_publish("cmd/relay", b"on", false).unwrap();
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
        quiet.mqtt_publish("cmd/relay", b"on", false),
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
        bare.mqtt_publish("cmd/relay", b"on", false),
        Err(MqttPublishReject::NoNetwork)
    );
    bare.advance_to(Time::from_ps(20 * MS));
    let mut diagnostics = Vec::new();
    let files = bare.outcome(&mut diagnostics).trace.unwrap().files();
    assert!(files.iter().all(|(name, _)| *name != "network.jsonl"));

    let mut session = open(&circuit(20, 10, &broker()), Vec::new(), BUDGET);
    for topic in ["", "a/#", "a/+", "bad\0name"] {
        assert_eq!(
            session.mqtt_publish(topic, b"on", false),
            Err(MqttPublishReject::Broker(
                orbe_net::MqttPublishError::InvalidTopic
            )),
            "{topic:?}"
        );
    }
    assert_eq!(session.mqtt_retained("cmd/relay"), Some(&b"off"[..]));
    session.advance_to(Time::from_ps(20 * MS));
    assert_eq!(
        session.mqtt_publish("cmd/relay", b"on", false),
        Err(MqttPublishReject::Ended)
    );
}

/// A publish without `RETAIN` moves the topic's latest payload and leaves the retained one, a
/// publish with it moves both, and an empty retained publish clears the retained one, as
/// MQTT 3.1.1 section 3.3.1.3 says.
#[test]
fn a_retained_publish_replaces_what_a_later_subscriber_is_given() {
    let mut session = open(&circuit(40, 10, &broker()), Vec::new(), BUDGET);
    let topic_and_retained = |session: &Session| {
        (
            session.mqtt_topic("cmd/relay").map(<[u8]>::to_vec),
            session.mqtt_retained("cmd/relay").map(<[u8]>::to_vec),
        )
    };
    assert_eq!(
        topic_and_retained(&session),
        (Some(b"off".to_vec()), Some(b"off".to_vec()))
    );
    session.advance_to(Time::from_ps(10 * MS));
    session.mqtt_publish("cmd/relay", b"on", false).unwrap();
    assert_eq!(
        topic_and_retained(&session),
        (Some(b"on".to_vec()), Some(b"off".to_vec()))
    );
    session.advance_to(Time::from_ps(20 * MS));
    session.mqtt_publish("cmd/relay", b"on", true).unwrap();
    assert_eq!(
        topic_and_retained(&session),
        (Some(b"on".to_vec()), Some(b"on".to_vec()))
    );
    session.advance_to(Time::from_ps(30 * MS));
    session.mqtt_publish("cmd/relay", b"", true).unwrap();
    assert_eq!(topic_and_retained(&session), (Some(Vec::new()), None));
    session.advance_to(Time::from_ps(40 * MS));
    let retained: Vec<bool> = session
        .network_rows()
        .iter()
        .filter_map(|row| match &row.event {
            orbe_net::Event::MqttPub { retain, .. } => Some(*retain),
            _ => None,
        })
        .collect();
    assert_eq!(retained, [false, true, true]);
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
            "schema mismatch at `network` (`GOT /x` is not a route; a route is `METHOD /path` with method GET, POST, PUT, PATCH, DELETE or HEAD, and a path that starts with `/` and has no `?` or space at line 1 column 324)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET config":{}}}}}"#,
            "schema mismatch at `network` (`GET config` is not a route; a route is `METHOD /path` with method GET, POST, PUT, PATCH, DELETE or HEAD, and a path that starts with `/` and has no `?` or space at line 1 column 328)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET /a?b":{}}}}}"#,
            "schema mismatch at `network` (`GET /a?b` is not a route; a route is `METHOD /path` with method GET, POST, PUT, PATCH, DELETE or HEAD, and a path that starts with `/` and has no `?` or space at line 1 column 326)",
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
            "schema mismatch at `network` (`` is not a retained topic; a retained topic is non-empty and has no `+`, `#` or NUL at line 1 column 328)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"mqtt":{"host":"mqtt.test","retained":{"cmd/#":"off"}}}"#,
            "schema mismatch at `network` (`cmd/#` is not a retained topic; a retained topic is non-empty and has no `+`, `#` or NUL at line 1 column 333)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"mqtt":{"host":"mqtt.test","retained":{"a/+":"off"}}}"#,
            "schema mismatch at `network` (`a/+` is not a retained topic; a retained topic is non-empty and has no `+`, `#` or NUL at line 1 column 331)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET /a b":{}}}}}"#,
            "schema mismatch at `network` (`GET /a b` is not a route; a route is `METHOD /path` with method GET, POST, PUT, PATCH, DELETE or HEAD, and a path that starts with `/` and has no `?` or space at line 1 column 326)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET /x ":{}}}}}"#,
            "schema mismatch at `network` (`GET /x ` is not a route; a route is `METHOD /path` with method GET, POST, PUT, PATCH, DELETE or HEAD, and a path that starts with `/` and has no `?` or space at line 1 column 325)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET /ok":{"body":"a","json":null}}}}}"#,
            "schema mismatch at `network` (a route has `body` or `json`, not both at line 1 column 347)",
        ),
        (
            "{\"ssid\":\"orbe\",\"bssid\":\"02:6f:72:62:65:01\",\"channel\":6,\"mqtt\":{\"host\":\"mqtt.test\",\"retained\":{\"a\\u0000b\":\"off\"}}}",
            "schema mismatch at `network` (`a\u{0}b` is not a retained topic; a retained topic is non-empty and has no `+`, `#` or NUL at line 1 column 336)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"mqtt":{"host":"mqtt.test","retained":{"cmd/relay":""}}}"#,
            "schema mismatch at `network` (`cmd/relay` has an empty retained payload, which retains nothing; give it a payload or leave the topic out at line 1 column 334)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET /ok":{"status":204,"body":"gone"}}}}}"#,
            "schema mismatch at `network` (`GET /ok` has status 204 and a body, which that status never sends; leave out `body` and `json` at line 1 column 351)",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET /ok":{"status":304,"json":null}}}}}"#,
            "schema mismatch at `network` (`GET /ok` has status 304 and a body, which that status never sends; leave out `body` and `json` at line 1 column 349)",
        ),
    ];
    for (network, message) in cases {
        assert_eq!(refuse(network), message);
    }
}

#[test]
fn a_host_and_a_broker_in_the_netlist_resolve() {
    let network = r#", "network": {
        "ssid": "orbe", "bssid": "02:6f:72:62:65:01", "channel": 6,
        "hosts": {
            "Plain.Orbe.Test": {"routes": {"GET /config": {"json": {"interval_s": 5}}}},
            "api.orbe.test": {"tls": true, "routes": {"POST /readings": {"status": 201, "body": "ok"}}}
        },
        "mqtt": {"host": "mqtt.orbe.test", "retained": {"cmd/relay": "off"}}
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
}

/// The same host, route key or retained topic spelled the same way twice is `netlist.syntax`.
/// The error names the map, as a repeated pin does.
#[test]
fn a_repeated_host_route_or_topic_is_syntax() {
    let cases = [
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"a.test":{"routes":{}},"a.test":{"routes":{"GET /x":{}}}}}"#,
            "duplicate host `a.test`",
            "network.hosts",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"hosts":{"app.test":{"routes":{"GET /x":{},"GET /x":{"status":500}}}}}"#,
            "duplicate route `GET /x`",
            "network.hosts.app.test.routes",
        ),
        (
            r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"mqtt":{"host":"mqtt.test","retained":{"cmd/relay":"off","cmd/relay":"on"}}}"#,
            "duplicate topic `cmd/relay`",
            "network.mqtt.retained",
        ),
    ];
    for (network, detail, path) in cases {
        let json = format!(
            r#"{{"version":1,"seed":0,"analysis":{{"op":{{}}}},"ground":"gnd","nets":["gnd"],"parts":[{{"name":"r1","kind":"resistor","pins":{{"a":"gnd","b":"gnd"}},"resistance":{{"value":1000.0,"unit":"ohm"}},"ratings":{{"power":null}}}}],"network":{network}}}"#
        );
        let found = crate::netlist::parse(json.as_bytes()).expect_err(detail);
        let Diagnostic::NetlistSyntax {
            path: got,
            detail: text,
            ..
        } = &found[0]
        else {
            panic!("{detail}: {found:?}");
        };
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].code(), "netlist.syntax");
        assert_eq!(got, path, "{text}");
        assert!(text.contains(detail), "{text}");
    }
}

/// `json: null` is the JSON text `null`, not an empty body.
#[test]
fn a_json_null_body_is_the_json_text_null() {
    let network = r#", "network": {
        "ssid": "orbe", "bssid": "02:6f:72:62:65:01", "channel": 6,
        "hosts": { "app.test": { "routes": { "GET /x": { "json": null } } } }
    }"#;
    let netlist = circuit(1, 1, network);
    let host = netlist
        .network()
        .unwrap()
        .http_hosts()
        .get("app.test")
        .unwrap();
    let shown = format!("{host:?}");
    assert!(shown.contains("Json(\"null\")"), "{shown}");
}

/// A publish at t = 0 is a row, whether or not the session has already stood there, and the
/// run does not depend on the steps taken around it.
#[test]
fn a_publish_at_zero_is_kept_however_the_run_is_split() {
    let netlist = circuit(100, 10, &broker());
    let once = |advance_first: bool, chunks: &[u64], landed: bool| {
        let mut session = open(&netlist, Vec::new(), BUDGET);
        if advance_first {
            assert_eq!(session.advance_to(Time::ZERO), Status::Running);
        }
        session.mqtt_publish("cmd/relay", b"on", false).unwrap();
        if landed {
            while let State::Running { next, .. } = &session.state {
                let at = next.at;
                session.advance_to(at);
            }
        } else {
            for &at in chunks {
                session.advance_to(Time::from_ps(at));
            }
            assert_eq!(session.advance_to(Time::from_ps(100 * MS)), Status::Stopped);
        }
        seen(&session)
    };
    let want = once(false, &[], false);
    let published = want
        .0
        .iter()
        .find(|row| row.contains("\"mqtt_pub\""))
        .unwrap();
    assert!(
        published.starts_with(r#"{"t_ps":0,"event":"mqtt_pub","sta":null"#),
        "{published}"
    );
    assert_eq!(
        want.0
            .iter()
            .filter(|row| row.contains("\"mqtt_pub\""))
            .count(),
        1,
        "{:?}",
        want.0
    );
    assert_eq!(want.1.as_deref(), Some(&b"on"[..]));
    assert_eq!(want.2.as_deref(), Some(&b"off"[..]));
    assert_eq!(once(true, &[], false), want, "after standing at t = 0");
    assert_eq!(
        once(false, &[MS, 10 * MS, 20 * MS], false),
        want,
        "in chunks"
    );
    assert_eq!(once(false, &[], true), want, "landed at every step");

    let mut on_step = open(&netlist, Vec::new(), BUDGET);
    assert_eq!(on_step.advance_to(Time::from_ps(10 * MS)), Status::Running);
    on_step.mqtt_publish("cmd/relay", b"on", false).unwrap();
    assert_eq!(on_step.advance_to(Time::from_ps(100 * MS)), Status::Stopped);
    let row = rows(&on_step)
        .into_iter()
        .find(|row| row.contains("\"mqtt_pub\""))
        .unwrap();
    assert!(
        row.starts_with(r#"{"t_ps":10000000000,"event":"mqtt_pub","sta":null"#),
        "{row}"
    );
}

fn mqtt_packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind, u8::try_from(body.len()).unwrap()];
    out.extend_from_slice(body);
    out
}

/// A client with a 1 s keep-alive, subscribed to `cmd/relay`, whose last packet is at 140 ms.
fn connected(netlist: &Netlist) -> Session {
    let mut session = open(netlist, Vec::new(), BUDGET);
    hear(&mut session, 120, management(11, &[0, 0, 1, 0, 0, 0]));
    let mut body = vec![0x31, 0x04, 0x0a, 0x00, 0, 4];
    body.extend(b"orbe");
    let rates = [0x82u8, 0x84, 0x8b, 0x96, 0x24, 0x30, 0x48, 0x6c];
    body.extend([1, rates.len() as u8]);
    body.extend(rates);
    hear(&mut session, 122, management(0, &body));
    assert_eq!(session.advance_to(Time::from_ps(124 * MS)), Status::Running);
    let sport = 40000u16;
    let isn = 0x2000_0000u32;
    hear(&mut session, 126, tcp_to(sport, 1883, isn, 0, 0x02, &[]));
    session.advance_to(Time::from_ps(130 * MS));
    let syn = segments(&session, sport)
        .into_iter()
        .find(|seg| seg.flags & 0x12 == 0x12)
        .expect("SYN-ACK");
    let mut cli = isn.wrapping_add(1);
    let srv = syn.seq.wrapping_add(1);
    hear(&mut session, 132, tcp_to(sport, 1883, cli, srv, 0x10, &[]));
    let connect = {
        let mut body = vec![0, 4];
        body.extend(b"MQTT");
        body.extend([4, 2]);
        body.extend(1u16.to_be_bytes());
        body.extend(2u16.to_be_bytes());
        body.extend(b"ka");
        mqtt_packet(0x10, &body)
    };
    hear(
        &mut session,
        136,
        tcp_to(sport, 1883, cli, srv, 0x18, &connect),
    );
    cli = cli.wrapping_add(connect.len() as u32);
    let subscribe = {
        let mut body = vec![0, 1, 0, 9];
        body.extend(b"cmd/relay");
        body.push(0);
        mqtt_packet(0x82, &body)
    };
    hear(
        &mut session,
        140,
        tcp_to(sport, 1883, cli, srv.wrapping_add(4), 0x18, &subscribe),
    );
    session.advance_to(Time::from_ps(150 * MS));
    assert_eq!(session.mqtt_clients().len(), 1, "{:?}", rows(&session));
    session
}

/// A live publish just after the broker drops a quiet client is a later row, in the log too,
/// for a run taken whole, in chunks, or landed at every step.
#[test]
fn a_publish_after_a_keepalive_stays_in_time_order() {
    let network = r#", "network": { "ssid": "orbe", "bssid": "02:6f:72:62:65:01", "channel": 6,
        "mqtt": { "host": "mqtt.orbe.test" } }"#;
    let netlist = circuit(2_000, 7, network);
    let mut probe = connected(&netlist);
    assert_eq!(probe.advance_to(Time::from_ps(2_000 * MS)), Status::Stopped);
    let disconn = probe
        .network_rows()
        .iter()
        .find(|row| matches!(row.event, orbe_net::Event::MqttDisconn { .. }))
        .expect("keep-alive disconnect")
        .at;
    let at = Time::from_ps(disconn.as_ps() + 1);

    let finish = |chunks: &[u64], landed: bool| -> Vec<String> {
        let mut session = connected(&netlist);
        for &stop in chunks.iter().filter(|&&stop| stop < at.as_ps()) {
            session.advance_to(Time::from_ps(stop));
        }
        assert_eq!(session.advance_to(at), Status::Running);
        session.mqtt_publish("cmd/relay", b"on", false).unwrap();
        if landed {
            while let State::Running { next, .. } = &session.state {
                let next_at = next.at;
                session.advance_to(next_at);
            }
        } else {
            assert_eq!(
                session.advance_to(Time::from_ps(2_000 * MS)),
                Status::Stopped
            );
        }
        let got = rows(&session);
        let times: Vec<u64> = session
            .network_rows()
            .iter()
            .map(|row| row.at.as_ps())
            .collect();
        assert!(times.windows(2).all(|pair| pair[0] <= pair[1]), "{got:#?}");
        let network = session.network_rows();
        let published = network
            .iter()
            .find(|row| matches!(row.event, orbe_net::Event::MqttPub { .. }))
            .unwrap();
        let gone = network
            .iter()
            .find(|row| matches!(row.event, orbe_net::Event::MqttDisconn { .. }))
            .unwrap();
        assert_eq!(gone.at, disconn);
        assert_eq!(published.at, at);
        assert!(gone.at < published.at);
        let mut diagnostics = Vec::new();
        let files = session.outcome(&mut diagnostics).trace.unwrap().files();
        let log = String::from_utf8(
            files
                .into_iter()
                .find(|(name, _)| *name == "network.jsonl")
                .expect("network.jsonl")
                .1,
        )
        .unwrap();
        let file_times: Vec<u64> = log
            .lines()
            .map(|line| {
                let value: serde_json::Value = serde_json::from_str(line).unwrap();
                value["t_ps"].as_u64().unwrap()
            })
            .collect();
        assert!(
            file_times.windows(2).all(|pair| pair[0] <= pair[1]),
            "{log}"
        );
        got
    };

    let want = finish(&[], false);
    assert_eq!(finish(&[1_500 * MS, 1_600 * MS], false), want, "in chunks");
    assert_eq!(finish(&[], true), want, "landed at every step");
}

/// A declared input at a landing has the rows up to it delivered while the last accepted step is
/// still before them. A network change there delivers none of them again.
#[test]
fn a_network_change_at_a_declared_input_keeps_each_row_once() {
    let network = r#", "world": { "light": { "value": 300.0, "unit": "lx" } }, "network": { "ssid": "orbe",
        "bssid": "02:6f:72:62:65:01", "channel": 6, "mqtt": { "host": "mqtt.orbe.test" } }"#;
    let netlist = circuit(2_000, 7, network);
    let mut probe = connected(&netlist);
    probe.advance_to(Time::from_ps(2_000 * MS));
    let gone = |session: &Session| -> Vec<Time> {
        (session.network_rows().iter())
            .filter(|row| matches!(row.event, orbe_net::Event::MqttDisconn { .. }))
            .map(|row| row.at)
            .collect()
    };
    let want = gone(&probe);
    assert_eq!(want.len(), 1);

    let changes: [fn(&mut Session); 3] = [
        |session| assert!(session.set_network_up(false).is_ok()),
        |session| assert!(session.set_network_rssi(-80).is_ok()),
        |session| assert!(session.mqtt_publish("cmd/relay", b"on", false).is_ok()),
    ];
    for change in changes {
        let mut session = connected(&netlist);
        let at = Time::from_ps(want[0].as_ps() + 1);
        let planned = Planned::World(WorldChange {
            quantity: Quantity::Light,
            at,
            value: Finite::new(10.0).unwrap(),
        });
        assert_eq!(session.declare(&[planned]), [Some(at)]);
        assert_eq!(session.advance_to(at), Status::Running);
        assert!(session.accepted() < want[0]);
        assert_eq!(gone(&session), want, "delivered at the declared input");
        change(&mut session);
        session.advance_to(Time::from_ps(2_000 * MS));
        assert_eq!(gone(&session), want);
        let times: Vec<Time> = session.network_rows().iter().map(|row| row.at).collect();
        assert!(times.is_sorted(), "{:#?}", rows(&session));
    }
}

/// An input declared for the very time a frame ends changes nothing on the network: the rows and the
/// frames are those of a run that declared none, whether the network changes before the input lands
/// or after, or not at all.
#[test]
fn a_frame_that_ends_at_a_declared_input_is_still_heard() {
    let network = r#", "world": { "light": { "value": 300.0, "unit": "lx" } }, "network": { "ssid": "orbe",
        "bssid": "02:6f:72:62:65:01", "channel": 6, "mqtt": { "host": "mqtt.orbe.test" } }"#;
    let netlist = circuit(2_000, 10, network);
    let publish = |session: &mut Session| {
        session
            .mqtt_publish("cmd/relay", b"on", false)
            .map(drop)
            .unwrap();
    };
    let start = || {
        let mut session = connected(&netlist);
        session.advance_to(Time::from_ps(300 * MS));
        publish(&mut session);
        session
    };
    let mut probe = start();
    probe.advance_to(Time::from_ps(2_000 * MS));
    let sent = segments(&probe, 40000)
        .into_iter()
        .find(|segment| segment.end.as_ps() > 300 * MS);
    let gone = (probe.network_rows().into_iter())
        .find(|row| matches!(row.event, orbe_net::Event::MqttDisconn { .. }));

    let changes: [&dyn Fn(&mut Session); 3] = [
        &|_| (),
        &|session| assert!(session.set_network_up(false).is_ok()),
        &publish,
    ];
    for at in [sent.unwrap().end, gone.unwrap().at] {
        let light = WorldChange {
            quantity: Quantity::Light,
            at,
            value: Finite::new(10.0).unwrap(),
        };
        for (k, change) in changes.iter().enumerate() {
            let run = |declared: bool, input_first: bool| {
                let mut session = start();
                if declared {
                    let planned = [Planned::World(light.clone())];
                    assert_eq!(session.declare(&planned), [Some(at)]);
                }
                session.advance_to(at);
                if input_first {
                    session.set(&light).unwrap();
                }
                change(&mut session);
                if !input_first {
                    session.set(&light).unwrap();
                }
                session.advance_to(Time::from_ps(2_000 * MS));
                let mut frames: Vec<_> = (session.actives.aired().iter())
                    .map(|(_, frame)| (frame.start, frame.end, frame.mpdu.to_vec()))
                    .collect();
                frames.dedup();
                (rows(&session), frames)
            };
            for input_first in [true, false] {
                assert!(
                    run(true, input_first) == run(false, input_first),
                    "change {k} at {at:?}, input first: {input_first}"
                );
            }
        }
    }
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
    tcp_to(sport, 80, seq, ack, flags, payload)
}

fn tcp_to(sport: u16, dport: u16, seq: u32, ack: u32, flags: u8, payload: &[u8]) -> Vec<u8> {
    let mut segment = Vec::new();
    segment.extend(sport.to_be_bytes());
    segment.extend(dport.to_be_bytes());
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

/// `up` false starts the access point down, and `set_network_up` brings it up at the time the
/// session has reached. `rssi_dbm` sets the signal and `set_network_rssi` changes it, within
/// -100 to -20 dBm. Both refuse after the stop and without a network.
#[test]
fn up_and_rssi_dbm_start_the_access_point_and_change_while_it_runs() {
    let mut session = open(
        &circuit(
            20,
            10,
            r#", "network": { "ssid": "orbe", "bssid": "02:6f:72:62:65:01", "channel": 6,
                "up": false, "rssi_dbm": -70 }"#,
        ),
        Vec::new(),
        BUDGET,
    );
    assert_eq!(session.network_rssi(), Some(-70));
    assert_eq!(session.advance_to(Time::from_ps(5 * MS)), Status::Running);
    session.set_network_up(true).unwrap();
    session.set_network_rssi(-80).unwrap();
    assert_eq!(session.network_rssi(), Some(-80));
    assert_eq!(session.set_network_rssi(-10), Err(NetworkReject::Rssi));
    assert_eq!(session.set_network_rssi(-101), Err(NetworkReject::Rssi));
    session.advance_to(Time::from_ps(20 * MS));
    assert_eq!(
        rows(&session),
        [
            r#"{"t_ps":0,"event":"ap_down"}"#,
            r#"{"t_ps":5000000000,"event":"ap_up"}"#,
        ]
    );
    assert_eq!(session.set_network_up(false), Err(NetworkReject::Ended));

    let mut bare = open(&circuit(20, 10, ""), Vec::new(), BUDGET);
    assert_eq!(bare.set_network_up(false), Err(NetworkReject::NoNetwork));
    assert_eq!(bare.set_network_rssi(-60), Err(NetworkReject::NoNetwork));
    assert_eq!(bare.network_rssi(), None);

    assert!(
        refuse(r#"{"ssid":"orbe","bssid":"02:6f:72:62:65:01","channel":6,"rssi_dbm":-10}"#)
            .contains("`rssi_dbm` is -100 to -20"),
    );
}

/// A network change solves the held step again. When that solve faults, the call says so, as
/// an input's does, so a caller does not report the change as one that ran.
#[test]
fn a_network_change_whose_re_solve_faults_returns_the_fault() {
    let network = r#", "network": { "ssid": "orbe", "bssid": "02:6f:72:62:65:01", "channel": 6,
        "mqtt": { "host": "mqtt.orbe.test" } }"#;
    let faulting = || {
        let mut session = open(&circuit(20, 10, network), Vec::new(), BUDGET);
        assert_eq!(session.advance_to(Time::from_ps(5 * MS)), Status::Running);
        assert!(session.accepted() < session.now());
        session.budget.steps = session.stats.landings;
        session
    };
    let mut up = faulting();
    assert_eq!(
        up.set_network_up(false).map(|applied| applied.status),
        Ok(Status::Faulted)
    );
    let mut rssi = faulting();
    assert_eq!(
        rssi.set_network_rssi(-80).map(|applied| applied.status),
        Ok(Status::Faulted)
    );
    let mut publish = faulting();
    assert_eq!(
        publish
            .mqtt_publish("cmd/relay", b"on", false)
            .map(|applied| applied.status),
        Ok(Status::Faulted)
    );
    for session in [up, rssi, publish] {
        assert_eq!(session.status(), Status::Faulted);
        assert_eq!(
            session.fault().map(Diagnostic::code),
            Some("solver.step_limit")
        );
    }
}
