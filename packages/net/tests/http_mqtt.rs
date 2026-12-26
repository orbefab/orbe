//! The HTTP/1.1 responder and the MQTT 3.1.1 broker on one subnet: a station resolves both
//! hostnames, does an HTTP GET and an MQTT CONNECT/SUBSCRIBE/PUBLISH on two connections, then
//! goes idle. A TCP retransmission, the HTTP keep-alive close and the MQTT keep-alive expiry
//! each fire at their own deadline, the HTTP and MQTT deadlines on the same picosecond, and the
//! run is identical when split at and around those deadlines and after clone plus rewind.

mod common;

use common::lan::{self, LEASE, ROUTER, TCP_ACK, TCP_FIN, TCP_PSH, TCP_SYN, TcpSegment};
use common::{Air, BSSID, Rng, STA, Script, clear, data_sent, ms};
use orbe_model::Time;
use orbe_model::air::{Ack, AirFrame};
use orbe_net::{
    Config, HTTP_PORT, HTTPS_PORT, HttpHost, HttpMethod, HttpRoute, KEEPALIVE_TIMEOUT_PS,
    MQTT_PORT, MqttConfig, Network, Security,
};

const HTTP_SPORT: u16 = 49200;
const MQTT_SPORT: u16 = 49201;
const HTTP_ISN: u32 = 0x1000;
const MQTT_ISN: u32 = 0x2000;
/// MQTT keep-alive in seconds; the broker expires a client 1.5 times this after its last packet.
const KEEP_ALIVE_S: u16 = 49;
const GET: &[u8] = b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n";
const RESPONSE: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 16\r\nConnection: keep-alive\r\n\r\n{\"interval_s\":5}";
const CONNACK: [u8; 4] = [0x20, 0x02, 0x00, 0x00];
const SUBACK: [u8; 5] = [0x90, 0x03, 0x00, 0x01, 0x01];

// The station's sends.
const SYN_HTTP_MS: f64 = 25.0;
const SYN_MQTT_MS: f64 = 35.0;
const CONNECT_MS: f64 = 45.0;
const GET_MS: f64 = 50.0;
const ACK_MQTT_MS: f64 = 1_000.0;
const PUBLISH_MS: f64 = 1_550.0;

// The deadlines. The CONNACK and SUBACK go unacknowledged until `ACK_MQTT_MS`, so TCP
// retransmits them one initial RTO (500 ms) after `CONNECT_MS`. The HTTP keep-alive idles out
// 75 s after the GET, and the MQTT client 1.5 x 49 s = 73.5 s after its PUBLISH, which is the
// same picosecond. Neither FIN is acknowledged, so both are retransmitted 500 ms later.
const TCP_RETRANSMIT_MS: f64 = CONNECT_MS + 500.0;
const IDLE_MS: f64 = GET_MS + 75_000.0;
const FIN_RETRANSMIT_MS: f64 = IDLE_MS + 500.0;
const UNTIL_MS: f64 = 76_000.0;

fn config() -> Config {
    Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_http_host(HttpHost::new("plain.orbe.test").route(
            HttpMethod::Get,
            "/config",
            HttpRoute::ok_json(r#"{"interval_s":5}"#),
        ))
        .unwrap()
        .with_mqtt(MqttConfig::new().with_host("mqtt.orbe.test"))
        .unwrap()
}

fn sta_tcp(sport: u16, dport: u16, seq: u32, ack: u32, flags: u8, payload: &[u8]) -> Vec<u8> {
    sta_tcp_wnd(sport, dport, seq, ack, flags, 5760, payload)
}

fn sta_tcp_wnd(
    sport: u16,
    dport: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    wnd: u16,
    payload: &[u8],
) -> Vec<u8> {
    let mss = (flags == TCP_SYN).then_some(1436);
    clear(
        STA,
        BSSID,
        &lan::tcp(
            LEASE, sport, ROUTER, dport, seq, ack, flags, wnd, mss, payload,
        ),
    )
}

fn str_field(out: &mut Vec<u8>, s: &[u8]) {
    out.extend((s.len() as u16).to_be_bytes());
    out.extend_from_slice(s);
}

fn packet(byte0: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![byte0, u8::try_from(body.len()).unwrap()];
    out.extend_from_slice(body);
    out
}

fn connect_and_subscribe() -> Vec<u8> {
    let mut connect = Vec::new();
    str_field(&mut connect, b"MQTT");
    connect.extend([4, 0x02]);
    connect.extend(KEEP_ALIVE_S.to_be_bytes());
    str_field(&mut connect, b"both-cli");
    let mut subscribe = vec![0x00, 0x01];
    str_field(&mut subscribe, b"cmd/#");
    subscribe.push(1);
    let mut flight = packet(0x10, &connect);
    flight.extend(packet(0x82, &subscribe));
    flight
}

fn publish() -> Vec<u8> {
    let mut body = Vec::new();
    str_field(&mut body, b"state/relay");
    body.extend_from_slice(b"on");
    packet(0x30, &body)
}

/// Every TCP segment the router sent, with the start of its frame.
fn sent_tcp(air: &Air) -> Vec<(Time, TcpSegment)> {
    data_sent(air)
        .into_iter()
        .filter(|f| {
            let msdu = &f.mpdu[24..];
            msdu.len() >= 28 && msdu[6..8] == [0x08, 0x00] && msdu[8 + 9] == 6
        })
        .map(|f| (f.start, lan::read_tcp(&f.mpdu[24..])))
        .collect()
}

/// The router's ISNs for the two connections, from a run of the script's prefix through both
/// SYNs.
fn server_isns() -> (u32, u32) {
    let probe = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(11.0), common::assoc(common::SSID, None))
        .send(
            ms(SYN_HTTP_MS),
            sta_tcp(HTTP_SPORT, HTTP_PORT, HTTP_ISN, 0, TCP_SYN, &[]),
        )
        .send(
            ms(SYN_MQTT_MS),
            sta_tcp(MQTT_SPORT, MQTT_PORT, MQTT_ISN, 0, TCP_SYN, &[]),
        );
    let mut air = Air::new(probe);
    let mut net = Network::new(config());
    air.run_through(&mut net, ms(SYN_MQTT_MS + 4.0));
    let segs = sent_tcp(&air);
    let isn = |port: u16| {
        segs.iter()
            .find(|(_, s)| s.dport == port && s.flags == TCP_SYN | TCP_ACK)
            .expect("SYN+ACK")
            .1
            .seq
    };
    (isn(HTTP_SPORT), isn(MQTT_SPORT))
}

fn script() -> Script {
    let (srv_http, srv_mqtt) = server_isns();
    let (srv_http, srv_mqtt) = (srv_http.wrapping_add(1), srv_mqtt.wrapping_add(1));
    let flight = connect_and_subscribe();
    let mqtt_seq = MQTT_ISN + 1;
    let mqtt_acked = srv_mqtt.wrapping_add((CONNACK.len() + SUBACK.len()) as u32);
    Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(11.0), common::assoc(common::SSID, None))
        .send(
            ms(15.0),
            clear(STA, BSSID, &lan::dns_query(0x0101, "plain.orbe.test", 1)),
        )
        .send(
            ms(18.0),
            clear(STA, BSSID, &lan::dns_query(0x0102, "mqtt.orbe.test", 1)),
        )
        .send(
            ms(SYN_HTTP_MS),
            sta_tcp(HTTP_SPORT, HTTP_PORT, HTTP_ISN, 0, TCP_SYN, &[]),
        )
        .send(
            ms(30.0),
            sta_tcp(HTTP_SPORT, HTTP_PORT, HTTP_ISN + 1, srv_http, TCP_ACK, &[]),
        )
        .send(
            ms(SYN_MQTT_MS),
            sta_tcp(MQTT_SPORT, MQTT_PORT, MQTT_ISN, 0, TCP_SYN, &[]),
        )
        .send(
            ms(40.0),
            sta_tcp(MQTT_SPORT, MQTT_PORT, mqtt_seq, srv_mqtt, TCP_ACK, &[]),
        )
        .send(
            ms(CONNECT_MS),
            sta_tcp(
                MQTT_SPORT,
                MQTT_PORT,
                mqtt_seq,
                srv_mqtt,
                TCP_PSH | TCP_ACK,
                &flight,
            ),
        )
        .send(
            ms(GET_MS),
            sta_tcp(
                HTTP_SPORT,
                HTTP_PORT,
                HTTP_ISN + 1,
                srv_http,
                TCP_PSH | TCP_ACK,
                GET,
            ),
        )
        .send(
            ms(60.0),
            sta_tcp(
                HTTP_SPORT,
                HTTP_PORT,
                HTTP_ISN + 1 + GET.len() as u32,
                srv_http.wrapping_add(RESPONSE.len() as u32),
                TCP_ACK,
                &[],
            ),
        )
        .send(
            ms(ACK_MQTT_MS),
            sta_tcp(
                MQTT_SPORT,
                MQTT_PORT,
                mqtt_seq + flight.len() as u32,
                mqtt_acked,
                TCP_ACK,
                &[],
            ),
        )
        .send(
            ms(PUBLISH_MS),
            sta_tcp(
                MQTT_SPORT,
                MQTT_PORT,
                mqtt_seq + flight.len() as u32,
                mqtt_acked,
                TCP_PSH | TCP_ACK,
                &publish(),
            ),
        )
}

/// The segments the router sent to `port` whose frames start in `[from, to)`.
fn segments_in(air: &Air, port: u16, from: f64, to: f64) -> Vec<(Time, TcpSegment)> {
    sent_tcp(air)
        .into_iter()
        .filter(|(at, s)| s.dport == port && ms(from) <= *at && *at < ms(to))
        .collect()
}

fn run(split: &mut dyn FnMut(Time, Time) -> Option<Time>) -> (Air, Network) {
    let mut air = Air::new(script());
    let mut net = Network::new(config());
    air.run(&mut net, ms(UNTIL_MS), split);
    (air, net)
}

#[test]
fn http_and_mqtt_timers_fire_at_their_own_deadlines_on_one_subnet() {
    assert_eq!(
        ms(IDLE_MS).as_ps(),
        ms(GET_MS).as_ps() + KEEPALIVE_TIMEOUT_PS,
        "the HTTP keep-alive deadline"
    );
    assert_eq!(
        ms(IDLE_MS).as_ps(),
        ms(PUBLISH_MS).as_ps() + u64::from(KEEP_ALIVE_S) * 1_500_000_000_000,
        "the MQTT keep-alive deadline is the same picosecond"
    );
    let (air, net) = run(&mut |_, _| None);

    // DNS answers both the HTTP host and the MQTT host with the router.
    let rows = air.rows_seen();
    for name in ["plain.orbe.test", "mqtt.orbe.test"] {
        assert!(
            rows.iter().any(|r| r.contains("\"event\":\"dns\"")
                && r.contains(&format!("\"name\":\"{name}\""))
                && r.contains("\"answer\":\"192.168.1.1\"")),
            "no DNS answer for {name}: {rows:#?}"
        );
    }

    // HTTP serves the GET and MQTT the CONNACK, SUBACK and PUBLISH.
    let http_rx: Vec<u8> = segments_in(&air, HTTP_SPORT, 0.0, IDLE_MS)
        .into_iter()
        .flat_map(|(_, s)| s.payload)
        .collect();
    assert_eq!(http_rx, RESPONSE);
    assert_eq!(net.http_requests().len(), 1);
    assert!(rows.iter().any(|r| r.contains("\"event\":\"http\"")
        && r.contains("\"path\":\"/config\"")
        && r.contains("\"status\":200")));
    let mqtt_first: Vec<(Time, TcpSegment)> = segments_in(&air, MQTT_SPORT, 0.0, IDLE_MS)
        .into_iter()
        .filter(|(_, s)| !s.payload.is_empty())
        .collect();
    let acks = [&CONNACK[..], &SUBACK[..]].concat();
    let (retransmit_at, retransmitted) = mqtt_first.last().expect("a retransmission");
    let first: Vec<u8> = mqtt_first[..mqtt_first.len() - 1]
        .iter()
        .flat_map(|(_, s)| s.payload.clone())
        .collect();
    assert_eq!(first, acks, "the CONNACK and SUBACK");
    assert_eq!(retransmitted.payload, acks, "one retransmission of both");
    for want in [
        "\"event\":\"mqtt_conn\",\"sta\":\"00:0d:93:82:36:3a\",\"client_id\":\"both-cli\"",
        "\"event\":\"mqtt_sub\",\"sta\":\"00:0d:93:82:36:3a\",\"topic\":\"cmd/#\"",
        "\"event\":\"mqtt_pub\",\"sta\":\"00:0d:93:82:36:3a\",\"topic\":\"state/relay\"",
    ] {
        assert!(rows.iter().any(|r| r.contains(want)), "no row {want}");
    }

    // The TCP retransmission goes out at its deadline, not before.
    assert!(
        ms(TCP_RETRANSMIT_MS) <= *retransmit_at && *retransmit_at < ms(TCP_RETRANSMIT_MS + 1.0),
        "retransmission at {retransmit_at:?}"
    );

    // No FIN before the shared idle deadline; at it, HTTP closes first, then MQTT.
    for port in [HTTP_SPORT, MQTT_SPORT] {
        assert!(
            segments_in(&air, port, 0.0, IDLE_MS)
                .iter()
                .all(|(_, s)| s.flags & TCP_FIN == 0),
            "early FIN to {port}"
        );
    }
    let fin = |port: u16, from: f64| {
        let segs = segments_in(&air, port, from, from + 1.0);
        let [(at, seg)] = <[_; 1]>::try_from(segs).expect("one FIN");
        assert_eq!(seg.flags & TCP_FIN, TCP_FIN, "a FIN to {port}");
        assert!(seg.payload.is_empty(), "a bare FIN to {port}");
        at
    };
    let http_fin = fin(HTTP_SPORT, IDLE_MS);
    let mqtt_fin = fin(MQTT_SPORT, IDLE_MS);
    assert!(
        http_fin < mqtt_fin,
        "HTTP's deadline fires before MQTT's on a tie"
    );
    let disconn = format!(
        r#"{{"t_ps":{},"event":"mqtt_disconn","sta":"00:0d:93:82:36:3a","reason":"keep_alive_timeout"}}"#,
        ms(IDLE_MS).as_ps()
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r.contains("\"event\":\"mqtt_disconn\""))
            .collect::<Vec<_>>(),
        [&disconn.as_str()]
    );

    // Neither FIN is acknowledged, so TCP retransmits both one RTO later.
    fin(HTTP_SPORT, FIN_RETRANSMIT_MS);
    fin(MQTT_SPORT, FIN_RETRANSMIT_MS);
    assert!(segments_in(&air, HTTP_SPORT, IDLE_MS + 1.0, FIN_RETRANSMIT_MS).is_empty());
    assert!(segments_in(&air, MQTT_SPORT, IDLE_MS + 1.0, FIN_RETRANSMIT_MS).is_empty());
}

#[test]
fn http_and_mqtt_on_one_subnet_split_and_rewind_identically() {
    let (want_air, want_net) = run(&mut |_, _| None);
    let deadlines = [TCP_RETRANSMIT_MS, IDLE_MS, FIN_RETRANSMIT_MS].map(|d| ms(d).as_ps());
    let around: Vec<Time> = deadlines
        .iter()
        .flat_map(|&d| [d - 1, d, d + 1])
        .map(Time::from_ps)
        .collect();

    // Steps that stop one picosecond before, at, and one picosecond after each deadline.
    let (air, net) = run(&mut |from, to| around.iter().copied().find(|&t| from < t && t < to));
    assert_eq!(air.seen, want_air.seen, "split at the deadlines");
    assert_eq!(net, want_net, "split at the deadlines");

    // Random steps.
    for seed in 1..=8u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let (air, net) = run(&mut |from, to| {
            let span = to.as_ps() - from.as_ps();
            if span < 2 || rng.below(8) == 0 {
                return None;
            }
            let reach = 1u64 << rng.below(40);
            Some(Time::from_ps(
                from.as_ps() + 1 + rng.below(reach.min(span - 1)),
            ))
        });
        assert_eq!(air.seen, want_air.seen, "split seed {seed}");
        assert_eq!(net, want_net, "split seed {seed}");
    }

    // Clone and rewind from checkpoints at and around each deadline.
    for &cut in &around {
        let mut air = Air::new(script());
        let mut net = Network::new(config());
        air.run_through(&mut net, cut);
        let (mut re_air, mut re_net) = (air.clone(), net.clone());

        air.run_through(&mut net, ms(UNTIL_MS));
        assert_eq!(air.seen, want_air.seen, "original past {cut:?}");
        assert_eq!(net, want_net, "original past {cut:?}");

        re_air.run_through(&mut re_net, ms(UNTIL_MS));
        assert_eq!(re_air.seen, want_air.seen, "rewind from {cut:?}");
        assert_eq!(re_net, want_net, "rewind from {cut:?}");
        assert_eq!(re_net.http_requests(), want_net.http_requests());
        assert_eq!(re_net.mqtt_clients(), want_net.mqtt_clients());
    }
}

/// MQTT on port 80 used to be swallowed by the HTTP acceptor, which answered CONNECT with 400.
/// The builders refuse the shared port instead, in either order, and the same for 443 and a
/// TCP listener.
#[test]
fn mqtt_on_port_80_is_not_swallowed_by_the_http_acceptor() {
    let base = Config::new(common::SSID, BSSID, common::channel(), Security::Open).unwrap();
    let plain = HttpHost::new("plain.orbe.test").route(HttpMethod::Get, "/ok", HttpRoute::ok("ok"));
    let tls = HttpHost::tls("api.orbe.test").route(HttpMethod::Get, "/ok", HttpRoute::ok("ok"));
    let on = |port: u16| {
        MqttConfig::new()
            .with_port(port)
            .with_host("mqtt.orbe.test")
    };

    assert!(
        base.clone()
            .with_http_host(plain.clone())
            .unwrap()
            .with_mqtt(on(HTTP_PORT))
            .is_none()
    );
    assert!(
        base.clone()
            .with_mqtt(on(HTTP_PORT))
            .unwrap()
            .with_http_host(plain.clone())
            .is_none()
    );
    assert!(
        base.clone()
            .with_http_host(tls.clone())
            .unwrap()
            .with_mqtt(on(443))
            .is_none()
    );
    assert!(
        base.clone()
            .with_mqtt(on(443))
            .unwrap()
            .with_http_host(tls)
            .is_none()
    );
    assert!(
        base.clone()
            .with_tcp_port(7000)
            .unwrap()
            .with_mqtt(on(7000))
            .is_none()
    );
    assert!(
        base.clone()
            .with_mqtt(on(7000))
            .unwrap()
            .with_tcp_port(7000)
            .is_none()
    );
    assert!(
        base.clone()
            .with_http_host(plain.clone())
            .unwrap()
            .with_tcp_port(HTTP_PORT)
            .is_none()
    );
    assert!(
        base.clone()
            .with_tcp_port(HTTP_PORT)
            .unwrap()
            .with_http_host(plain.clone())
            .is_none()
    );
    assert!(
        base.clone()
            .with_http_host(plain.clone())
            .unwrap()
            .with_mqtt(MqttConfig::new().with_host("mqtt.orbe.test"))
            .is_some()
    );
    assert!(
        base.clone()
            .with_http_host(plain)
            .unwrap()
            .with_http_host(HttpHost::new("other.orbe.test"))
            .is_some()
    );
    assert!(
        base.with_http_host(HttpHost::tls("api.orbe.test"))
            .unwrap()
            .with_mqtt(on(HTTP_PORT))
            .is_some()
    );
}

/// `add_http_host` refuses a port HTTP, HTTPS, TCP or the broker already has, and leaves an
/// MQTT broker on port 80 answering CONNECT. A second host of a scheme that is already
/// listening is installed.
#[test]
fn add_http_host_refuses_a_port_another_listener_has() {
    let base = Config::new(common::SSID, BSSID, common::channel(), Security::Open).unwrap();
    let plain = HttpHost::new("plain.orbe.test").route(HttpMethod::Get, "/ok", HttpRoute::ok("ok"));
    let tls = HttpHost::tls("api.orbe.test").route(HttpMethod::Get, "/ok", HttpRoute::ok("ok"));

    let mut broker = Network::new(
        base.clone()
            .with_mqtt(
                MqttConfig::new()
                    .with_port(HTTP_PORT)
                    .with_host("mqtt.orbe.test"),
            )
            .unwrap(),
    );
    assert!(!broker.add_http_host(plain.clone()));
    let back = mqtt_handshake(broker, HTTP_PORT);
    assert!(
        back.windows(CONNACK.len()).any(|window| window == CONNACK),
        "CONNECT was not answered with CONNACK: {}",
        String::from_utf8_lossy(&back)
    );

    let mut https = Network::new(
        base.clone()
            .with_mqtt(MqttConfig::new().with_port(443).with_host("mqtt.orbe.test"))
            .unwrap(),
    );
    assert!(!https.add_http_host(tls));

    let mut tcp = Network::new(base.clone().with_tcp_port(HTTP_PORT).unwrap());
    assert!(!tcp.add_http_host(plain.clone()));

    let mut free = Network::new(
        base.with_mqtt(MqttConfig::new().with_host("mqtt.orbe.test"))
            .unwrap(),
    );
    assert!(free.add_http_host(plain));
    assert!(free.add_http_host(HttpHost::new("other.orbe.test")));
}

/// A port opened with `tcp_listen` is the same clash as a port opened with `with_tcp_port`.
/// The other order keeps the host: `tcp_listen` on a port the host already holds does not take
/// the accepted connections.
#[test]
fn http_host_and_tcp_listen_do_not_take_each_others_port() {
    let base = Config::new(common::SSID, BSSID, common::channel(), Security::Open).unwrap();
    let plain =
        HttpHost::new("plain.orbe.test").route(HttpMethod::Get, "/ok", HttpRoute::ok("pong"));
    let tls = HttpHost::tls("api.orbe.test").route(HttpMethod::Get, "/ok", HttpRoute::ok("pong"));

    let mut app = Network::new(base.clone());
    assert!(app.tcp_listen(HTTP_PORT), "port 80 is free");
    assert!(
        !app.add_http_host(plain.clone()),
        "plain host took a port opened with tcp_listen"
    );
    let mut aired = Vec::new();
    let srv = connect_tcp(&mut app, &mut aired, 41011, HTTP_PORT, 0x2100).expect("SYN+ACK");
    let req = b"GET /ok HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n";
    hear_frame(
        &mut app,
        &mut aired,
        ms(70.0),
        sta_tcp(41011, HTTP_PORT, 0x2101, srv, TCP_PSH | TCP_ACK, req),
    );
    run_net(&mut app, &mut aired, ms(100.0));
    let back = tcp_bytes(&aired, 41011);
    assert!(
        !back.windows(8).any(|window| window == b"HTTP/1.1"),
        "refused host still answered: {}",
        String::from_utf8_lossy(&back)
    );
    let id = app
        .tcp_accept(HTTP_PORT)
        .expect("app listener lost the accept");
    let got = app.tcp_read(ms(100.0), id).unwrap();
    assert_eq!(got, req, "app did not receive the request bytes");

    let mut https_app = Network::new(base.clone());
    assert!(https_app.tcp_listen(HTTPS_PORT), "port 443 is free");
    assert!(
        !https_app.add_http_host(tls.clone()),
        "TLS host took a port opened with tcp_listen"
    );
    let mut aired = Vec::new();
    connect_tcp(&mut https_app, &mut aired, 41012, HTTPS_PORT, 0x2200).expect("SYN+ACK");
    assert!(
        https_app.tcp_accept(HTTPS_PORT).is_some(),
        "app listener on 443 lost the accept after a refused TLS host"
    );

    let mut host = Network::new(base.clone());
    assert!(host.add_http_host(plain));
    assert!(
        !host.tcp_listen(HTTP_PORT),
        "tcp_listen took a port the plain host holds"
    );
    let mut aired = Vec::new();
    let srv = connect_tcp(&mut host, &mut aired, 41013, HTTP_PORT, 0x2300).expect("SYN+ACK");
    hear_frame(
        &mut host,
        &mut aired,
        ms(70.0),
        sta_tcp(41013, HTTP_PORT, 0x2301, srv, TCP_PSH | TCP_ACK, req),
    );
    run_net(&mut host, &mut aired, ms(100.0));
    let back = tcp_bytes(&aired, 41013);
    assert!(
        back.windows(b"pong".len()).any(|window| window == b"pong"),
        "HTTP host stopped answering after tcp_listen: {}",
        String::from_utf8_lossy(&back)
    );
    assert!(
        host.tcp_accept(HTTP_PORT).is_none(),
        "tcp_listen took an accepted connection from the HTTP host"
    );

    let mut tls_host = Network::new(base);
    assert!(tls_host.add_http_host(tls));
    assert!(
        !tls_host.tcp_listen(HTTPS_PORT),
        "tcp_listen took a port the TLS host holds"
    );
    let mut aired = Vec::new();
    connect_tcp(&mut tls_host, &mut aired, 41014, HTTPS_PORT, 0x2400).expect("SYN+ACK");
    assert!(
        tls_host.tcp_accept(HTTPS_PORT).is_none(),
        "tcp_listen took an accepted connection from the HTTPS host"
    );
}

#[test]
fn tcp_unlisten_leaves_a_host_and_the_broker_listening() {
    let base = Config::new(common::SSID, BSSID, common::channel(), Security::Open).unwrap();
    let plain =
        HttpHost::new("plain.orbe.test").route(HttpMethod::Get, "/ok", HttpRoute::ok("pong"));
    let tls = HttpHost::tls("api.orbe.test").route(HttpMethod::Get, "/ok", HttpRoute::ok("pong"));
    let get = b"GET /ok HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n";

    let mut host = Network::new(base.clone());
    assert!(host.add_http_host(plain.clone()));
    assert!(!host.tcp_listen(HTTP_PORT));
    host.tcp_unlisten(HTTP_PORT);
    let mut aired = Vec::new();
    join(&mut host, &mut aired);
    let srv = connect_at(&mut host, &mut aired, 30.0, 42010, HTTP_PORT, 0x3100).expect("SYN+ACK");
    hear_frame(
        &mut host,
        &mut aired,
        ms(50.0),
        sta_tcp(42010, HTTP_PORT, 0x3101, srv, TCP_PSH | TCP_ACK, get),
    );
    run_net(&mut host, &mut aired, ms(80.0));
    let back = tcp_bytes(&aired, 42010);
    assert!(
        back.windows(b"pong".len()).any(|window| window == b"pong"),
        "HTTP host stopped answering after tcp_unlisten: {}",
        String::from_utf8_lossy(&back)
    );
    assert!(host.tcp_accept(HTTP_PORT).is_none());

    let mut tls_host = Network::new(base.clone());
    assert!(tls_host.add_http_host(tls));
    assert!(!tls_host.tcp_listen(HTTPS_PORT));
    tls_host.tcp_unlisten(HTTPS_PORT);
    let mut aired = Vec::new();
    join(&mut tls_host, &mut aired);
    connect_at(&mut tls_host, &mut aired, 30.0, 42011, HTTPS_PORT, 0x3200).expect("SYN+ACK");
    assert!(
        tcp_to_station(&aired, 42011)
            .iter()
            .all(|seg| seg.flags & lan::TCP_RST == 0),
        "TLS host was reset after tcp_unlisten"
    );
    assert!(tls_host.tcp_accept(HTTPS_PORT).is_none());

    for port in [MQTT_PORT, 7000] {
        let mut broker = Network::new(
            base.clone()
                .with_mqtt(MqttConfig::new().with_port(port))
                .unwrap(),
        );
        assert!(
            !broker.tcp_listen(port),
            "tcp_listen took the broker port {port}"
        );
        broker.tcp_unlisten(port);
        let back = broker_connack(&mut broker, port);
        assert!(
            back.windows(CONNACK.len()).any(|window| window == CONNACK),
            "broker on {port} stopped answering after tcp_unlisten: {}",
            String::from_utf8_lossy(&back)
        );
        assert!(broker.tcp_accept(port).is_none());
    }

    let mut app = Network::new(base.clone());
    assert!(app.tcp_listen(8080));
    assert!(app.tcp_listen(8080), "a second listen is the same listener");
    app.tcp_unlisten(8080);
    let mut aired = Vec::new();
    join(&mut app, &mut aired);
    assert!(
        connect_at(&mut app, &mut aired, 30.0, 42012, 8080, 0x3300).is_none(),
        "unlistened app port still completed a handshake"
    );
    assert!(
        tcp_to_station(&aired, 42012)
            .iter()
            .any(|seg| seg.flags & lan::TCP_RST != 0),
        "unlistened app port did not reset the SYN"
    );
    assert!(app.tcp_listen(8080));
    connect_at(&mut app, &mut aired, 80.0, 42013, 8080, 0x3400).expect("SYN+ACK after listen");

    let mut released = Network::new(base.clone().with_tcp_port(HTTP_PORT).unwrap());
    released.tcp_unlisten(HTTP_PORT);
    assert!(
        released.add_http_host(plain.clone()),
        "a closed application port still blocked the host"
    );
    let mut aired = Vec::new();
    join(&mut released, &mut aired);
    let srv =
        connect_at(&mut released, &mut aired, 30.0, 42014, HTTP_PORT, 0x3500).expect("SYN+ACK");
    hear_frame(
        &mut released,
        &mut aired,
        ms(50.0),
        sta_tcp(42014, HTTP_PORT, 0x3501, srv, TCP_PSH | TCP_ACK, get),
    );
    run_net(&mut released, &mut aired, ms(80.0));
    let back = tcp_bytes(&aired, 42014);
    assert!(
        back.windows(b"pong".len()).any(|window| window == b"pong"),
        "host on a released port did not answer: {}",
        String::from_utf8_lossy(&back)
    );

    let mut runtime = Network::new(base);
    assert!(runtime.tcp_listen(HTTP_PORT));
    runtime.tcp_unlisten(HTTP_PORT);
    assert!(runtime.add_http_host(plain));
}

/// One station that accepts in-order bytes up to the window it advertises at each time.
struct WindowDrive<F> {
    sport: u16,
    dport: u16,
    cli: u32,
    rcv: u32,
    from: u64,
    to: u64,
    step: u64,
    wnd: F,
}

/// Accepts in-order bytes up to the advertised window and answers every segment.
fn drive_window(
    net: &mut Network,
    aired: &mut Vec<AirFrame>,
    drive: WindowDrive<impl Fn(u64) -> u16>,
) -> (Vec<u8>, bool, usize) {
    let WindowDrive {
        sport,
        dport,
        cli,
        mut rcv,
        from,
        to,
        step,
        wnd,
    } = drive;
    let mut got = Vec::new();
    let mut seen = tcp_to_station(aired, sport).len();
    let mut rst = false;
    let mut dup = 0usize;
    let mut last_adv = 8_000u16;
    let mut t = from;
    while t <= to {
        run_net(net, aired, ms(t as f64));
        let segs = tcp_to_station(aired, sport);
        let new = segs[seen..].to_vec();
        seen = segs.len();
        let mut room = u32::from(wnd(t));
        let mut reply = false;
        for seg in new {
            if seg.flags & lan::TCP_RST != 0 {
                rst = true;
                continue;
            }
            if seg.flags & TCP_SYN != 0 {
                continue;
            }
            let behind = rcv.wrapping_sub(seg.seq);
            if !seg.payload.is_empty() && (behind as i32) > 0 {
                dup += (behind as usize).min(seg.payload.len());
            }
            if !seg.payload.is_empty()
                && (behind as i32) >= 0
                && (behind as usize) < seg.payload.len()
            {
                let fresh = &seg.payload[behind as usize..];
                let take = fresh.len().min(room as usize);
                room = room.saturating_sub(take as u32);
                got.extend_from_slice(&fresh[..take]);
                rcv = rcv.wrapping_add(take as u32);
            }
            reply = true;
        }
        let adv = u16::try_from(room).unwrap_or(u16::MAX);
        if adv > last_adv && (last_adv == 0 || u32::from(adv - last_adv) >= 536) {
            reply = true;
        }
        if reply {
            hear_frame(
                net,
                aired,
                ms(t as f64),
                sta_tcp_wnd(sport, dport, cli, rcv, TCP_ACK, adv, &[]),
            );
            last_adv = adv;
        }
        t += step;
    }
    (got, rst, dup)
}

#[test]
fn http_response_reaches_a_station_that_closes_its_window() {
    let body: String = (0..6_000)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let cfg = Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_http_host(HttpHost::new("plain.orbe.test").route(
            HttpMethod::Get,
            "/big",
            HttpRoute::ok(body.clone()),
        ))
        .unwrap();
    let mut net = Network::new(cfg);
    let mut aired = Vec::new();
    join(&mut net, &mut aired);
    let sport = 43000u16;
    let srv = connect_at(&mut net, &mut aired, 30.0, sport, HTTP_PORT, 0x7000).expect("SYN+ACK");
    let get = b"GET /big HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n";
    hear_frame(
        &mut net,
        &mut aired,
        ms(50.0),
        sta_tcp(sport, HTTP_PORT, 0x7001, srv, TCP_PSH | TCP_ACK, get),
    );
    let cli = 0x7001 + get.len() as u32;
    let (got, rst, dup) = drive_window(
        &mut net,
        &mut aired,
        WindowDrive {
            sport,
            dport: HTTP_PORT,
            cli,
            rcv: srv,
            from: 60,
            to: 24_000,
            step: 200,
            wnd: |t| {
                if t < 200 {
                    1436
                } else if t < 22_000 {
                    0
                } else {
                    8_000
                }
            },
        },
    );
    let text = String::from_utf8_lossy(&got);
    assert!(!rst, "HTTP response was reset");
    assert_eq!(dup, 0, "HTTP response repeated accepted bytes");
    assert!(
        text.ends_with(&body),
        "HTTP body incomplete: {} bytes",
        got.len()
    );
}

#[test]
fn mqtt_publish_reaches_a_subscriber_that_closes_its_window() {
    let cfg = Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_mqtt(MqttConfig::new().with_host("mqtt.orbe.test"))
        .unwrap();
    let mut net = Network::new(cfg);
    let mut aired = Vec::new();
    join(&mut net, &mut aired);
    let sport = 43001u16;
    let isn = 0x9000u32;
    let srv = connect_at(&mut net, &mut aired, 30.0, sport, MQTT_PORT, isn).expect("SYN+ACK");
    let mut flight = Vec::new();
    let mut body = vec![0, 4];
    body.extend(b"MQTT");
    body.extend([4, 2]);
    body.extend(0u16.to_be_bytes());
    body.extend(5u16.to_be_bytes());
    body.extend(b"cport");
    flight.extend(packet(0x10, &body));
    let mut sub = vec![0x00, 0x01];
    str_field(&mut sub, b"cmd/#");
    sub.push(0);
    flight.extend(packet(0x82, &sub));
    hear_frame(
        &mut net,
        &mut aired,
        ms(50.0),
        sta_tcp(sport, MQTT_PORT, isn + 1, srv, TCP_PSH | TCP_ACK, &flight),
    );
    let cli = isn + 1 + flight.len() as u32;
    run_net(&mut net, &mut aired, ms(70.0));
    let pre = tcp_bytes(&aired, sport);
    let srv = srv.wrapping_add(pre.len() as u32);
    hear_frame(
        &mut net,
        &mut aired,
        ms(80.0),
        sta_tcp_wnd(sport, MQTT_PORT, cli, srv, TCP_ACK, 8_000, &[]),
    );
    let payload: Vec<u8> = (0..6_000).map(|i| (i % 251) as u8).collect();
    run_net(&mut net, &mut aired, ms(100.0));
    net.mqtt_publish(ms(100.0), "cmd/x", &payload, false)
        .unwrap();
    let (got, rst, dup) = drive_window(
        &mut net,
        &mut aired,
        WindowDrive {
            sport,
            dport: MQTT_PORT,
            cli,
            rcv: srv,
            from: 100,
            to: 24_000,
            step: 200,
            wnd: |t| {
                if t < 200 {
                    1436
                } else if t < 22_000 {
                    0
                } else {
                    8_000
                }
            },
        },
    );
    assert!(!rst, "MQTT publish was reset");
    assert_eq!(dup, 0, "MQTT publish repeated accepted bytes");
    assert!(
        got.windows(payload.len()).any(|window| window == payload),
        "MQTT payload incomplete: {} bytes, clients {:?}",
        got.len(),
        net.mqtt_clients().len()
    );
}

fn join(net: &mut Network, aired: &mut Vec<AirFrame>) {
    hear_frame(net, aired, ms(10.0), common::auth(0, 1));
    hear_frame(net, aired, ms(12.0), common::assoc(common::SSID, None));
}

fn connect_at(
    net: &mut Network,
    aired: &mut Vec<AirFrame>,
    at: f64,
    sport: u16,
    port: u16,
    isn: u32,
) -> Option<u32> {
    hear_frame(
        net,
        aired,
        ms(at),
        sta_tcp(sport, port, isn, 0, TCP_SYN, &[]),
    );
    run_net(net, aired, ms(at + 10.0));
    let synack = tcp_to_station(aired, sport)
        .into_iter()
        .find(|seg| seg.flags & TCP_SYN != 0)?;
    if synack.flags & lan::TCP_RST != 0 {
        return None;
    }
    let srv = synack.seq.wrapping_add(1);
    hear_frame(
        net,
        aired,
        ms(at + 12.0),
        sta_tcp(sport, port, isn + 1, srv, TCP_ACK, &[]),
    );
    Some(srv)
}

fn broker_connack(net: &mut Network, port: u16) -> Vec<u8> {
    let mut aired = Vec::new();
    join(net, &mut aired);
    let sport = 41020u16;
    let isn = 0x3600u32;
    let srv = connect_at(net, &mut aired, 30.0, sport, port, isn).unwrap_or(0);
    let mut body = vec![0, 4];
    body.extend(b"MQTT");
    body.extend([4, 2]);
    body.extend(0u16.to_be_bytes());
    body.extend(5u16.to_be_bytes());
    body.extend(b"cport");
    let connect = packet(0x10, &body);
    hear_frame(
        net,
        &mut aired,
        ms(50.0),
        sta_tcp(sport, port, isn + 1, srv, TCP_PSH | TCP_ACK, &connect),
    );
    run_net(net, &mut aired, ms(80.0));
    tcp_bytes(&aired, sport)
}

fn connect_tcp(
    net: &mut Network,
    aired: &mut Vec<AirFrame>,
    sport: u16,
    port: u16,
    isn: u32,
) -> Option<u32> {
    hear_frame(net, aired, ms(10.0), common::auth(0, 1));
    hear_frame(net, aired, ms(12.0), common::assoc(common::SSID, None));
    hear_frame(
        net,
        aired,
        ms(30.0),
        sta_tcp(sport, port, isn, 0, TCP_SYN, &[]),
    );
    run_net(net, aired, ms(50.0));
    let synack = tcp_to_station(aired, sport)
        .into_iter()
        .find(|seg| seg.flags & TCP_SYN != 0)?;
    let srv = synack.seq.wrapping_add(1);
    hear_frame(
        net,
        aired,
        ms(55.0),
        sta_tcp(sport, port, isn + 1, srv, TCP_ACK, &[]),
    );
    Some(srv)
}

fn tcp_bytes(frames: &[AirFrame], sport: u16) -> Vec<u8> {
    tcp_to_station(frames, sport)
        .into_iter()
        .flat_map(|seg| seg.payload)
        .collect()
}

fn mqtt_handshake(mut net: Network, port: u16) -> Vec<u8> {
    let mut aired = Vec::new();
    let sport = 41001u16;
    let isn = 0x2000u32;
    hear_frame(&mut net, &mut aired, ms(10.0), common::auth(0, 1));
    hear_frame(
        &mut net,
        &mut aired,
        ms(12.0),
        common::assoc(common::SSID, None),
    );
    hear_frame(
        &mut net,
        &mut aired,
        ms(30.0),
        sta_tcp(sport, port, isn, 0, TCP_SYN, &[]),
    );
    run_net(&mut net, &mut aired, ms(50.0));
    let Some(synack) = tcp_to_station(&aired, sport)
        .into_iter()
        .find(|seg| seg.flags & TCP_SYN != 0)
    else {
        return Vec::new();
    };
    let srv = synack.seq.wrapping_add(1);
    hear_frame(
        &mut net,
        &mut aired,
        ms(55.0),
        sta_tcp(sport, port, isn + 1, srv, TCP_ACK, &[]),
    );
    let mut body = vec![0, 4];
    body.extend(b"MQTT");
    body.extend([4, 2]);
    body.extend(0u16.to_be_bytes());
    body.extend(5u16.to_be_bytes());
    body.extend(b"cport");
    let connect = packet(0x10, &body);
    hear_frame(
        &mut net,
        &mut aired,
        ms(70.0),
        sta_tcp(sport, port, isn + 1, srv, TCP_PSH | TCP_ACK, &connect),
    );
    run_net(&mut net, &mut aired, ms(100.0));
    tcp_to_station(&aired, sport)
        .into_iter()
        .flat_map(|seg| seg.payload)
        .collect()
}

fn run_net(net: &mut Network, aired: &mut Vec<AirFrame>, until: Time) {
    while let Some(stop) = net.run_until(until) {
        let mut frame = None;
        net.take_aired(|got| frame = Some(got));
        let Some(frame) = frame else {
            continue;
        };
        let ack = if frame.mpdu.len() >= 10 && frame.mpdu[4..10] == STA.0 {
            Ack::Acked
        } else {
            Ack::None
        };
        net.acked(stop.at, ack);
        aired.push(frame);
    }
}

fn hear_frame(net: &mut Network, aired: &mut Vec<AirFrame>, at: Time, mpdu: Vec<u8>) {
    run_net(net, aired, at);
    net.hear(at, &common::from_station(at, &mpdu), common::SIGNAL);
}

fn tcp_to_station(frames: &[AirFrame], sport: u16) -> Vec<TcpSegment> {
    frames
        .iter()
        .filter_map(|frame| {
            let mpdu = frame.mpdu.as_ref();
            if mpdu.len() < 52 || mpdu[0] != 0x08 {
                return None;
            }
            let msdu = &mpdu[24..];
            if msdu.len() < 28 || msdu[6..8] != [0x08, 0x00] || msdu[8 + 9] != 6 {
                return None;
            }
            let seg = lan::read_tcp(msdu);
            (seg.dport == sport).then_some(seg)
        })
        .collect()
}
