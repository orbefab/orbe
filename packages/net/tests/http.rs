//! Deterministic HTTP/1.1 responder over the 802.11 air: dynamic DNS resolution, port 80
//! listener on top of server TCP, multi-segment and single-byte buffering, split POST headers
//! and bodies, keep-alive reuse, `Connection: close`, `Host` virtual hosting, 404/405,
//! malformed and unsupported request handling (400/501), and split + `Clone`-rewind determinism.

mod common;

use common::lan::{self, LEASE, ROUTER, TCP_ACK, TCP_FIN, TCP_PSH, TCP_RST, TCP_SYN, TcpSegment};
use common::{
    ANONCE, Air, BSSID, PASSPHRASE, Rng, STA, Script, Seen, Supplicant, clear, data_sent, ms,
};
use orbe_model::Time;
use orbe_net::{
    Config, HTTP_PORT, HttpHost, HttpMethod, HttpRoute, HttpScheme, MAX_HEADER_BYTES, MAX_HEADERS,
    Network, Security, Subnet,
};

fn base_http_config(security: Security) -> Config {
    Config::new(common::SSID, BSSID, common::channel(), security)
        .unwrap()
        .with_http_host(
            HttpHost::new("plain.orbe.test")
                .route(
                    HttpMethod::Get,
                    "/config",
                    HttpRoute::ok_json(r#"{"interval_s":5}"#),
                )
                .route(HttpMethod::Head, "/config", HttpRoute::ok("head-sized"))
                .route(HttpMethod::Post, "/readings", HttpRoute::text(201, "ok")),
        )
        .with_http_host(HttpHost::new("other.orbe.test").route(
            HttpMethod::Post,
            "/echo",
            HttpRoute::ok("accepted"),
        ))
        .with_http_host(HttpHost::tls("api.orbe.test").route(
            HttpMethod::Post,
            "/readings",
            HttpRoute::text(201, "tls-ok"),
        ))
}

#[allow(clippy::too_many_arguments)]
fn sta_tcp(
    sport: u16,
    dport: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    wnd: u16,
    mss: Option<u16>,
    payload: &[u8],
) -> Vec<u8> {
    clear(
        STA,
        BSSID,
        &lan::tcp(
            LEASE, sport, ROUTER, dport, seq, ack, flags, wnd, mss, payload,
        ),
    )
}

fn sent_tcp(air: &Air) -> Vec<TcpSegment> {
    data_sent(air)
        .into_iter()
        .filter_map(|f| {
            let msdu = &f.mpdu[24..];
            if msdu.len() >= 28 && msdu[6..8] == [0x08, 0x00] && msdu[8 + 9] == 6 {
                Some(lan::read_tcp(msdu))
            } else {
                None
            }
        })
        .collect()
}

fn run_step(net: &mut Network, air: &mut Air, until: Time) {
    while let Some(stop) = net.run_until(until) {
        net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
        if stop.record {
            let mut aired = None;
            net.take_aired(|f| aired = Some(f));
            if let Some(frame) = aired {
                let ack = if frame.mpdu[4..10] == STA.0 {
                    orbe_model::air::Ack::Acked
                } else {
                    orbe_model::air::Ack::None
                };
                net.acked(stop.at, ack);
                net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
                air.seen.push(Seen::Aired(frame, ack));
            }
        }
    }
    net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
}

fn deliver_at(net: &mut Network, air: &mut Air, at: Time, mpdu: Vec<u8>) {
    run_step(net, air, at);
    let frame = common::from_station(at, &mpdu);
    let ack = net.hear(at, &frame, common::SIGNAL);
    net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
    air.seen.push(Seen::Heard(at, ack));
}

/// Drives one client-side TCP stream on an open network against port 80.
struct ClientStream {
    sport: u16,
    cli_seq: u32,
    srv_seq: u32,
    t_ms: f64,
    seen_segs: usize,
    rx_bytes: Vec<u8>,
    srv_fin: bool,
    srv_rst: bool,
}

impl ClientStream {
    fn open(net: &mut Network, air: &mut Air, sport: u16, start_ms: f64) -> ClientStream {
        let cli_isn = 0x2000_0000u32.wrapping_add(u32::from(sport) * 17);
        let seen_before = sent_tcp(air).len();
        deliver_at(
            net,
            air,
            ms(start_ms),
            sta_tcp(sport, HTTP_PORT, cli_isn, 0, TCP_SYN, 5760, Some(1436), &[]),
        );
        run_step(net, air, ms(start_ms + 3.0));
        let all = sent_tcp(air);
        let sa = all[seen_before..]
            .iter()
            .find(|s| s.dport == sport)
            .expect("SYN+ACK from server");
        assert_eq!(sa.flags, TCP_SYN | TCP_ACK, "expected SYN+ACK, got {sa:?}");
        let srv_seq = sa.seq.wrapping_add(1);
        let cli_seq = cli_isn.wrapping_add(1);

        deliver_at(
            net,
            air,
            ms(start_ms + 4.0),
            sta_tcp(sport, HTTP_PORT, cli_seq, srv_seq, TCP_ACK, 5760, None, &[]),
        );
        run_step(net, air, ms(start_ms + 5.0));

        ClientStream {
            sport,
            cli_seq,
            srv_seq,
            t_ms: start_ms + 6.0,
            seen_segs: sent_tcp(air).len(),
            rx_bytes: Vec::new(),
            srv_fin: false,
            srv_rst: false,
        }
    }

    fn send(&mut self, net: &mut Network, air: &mut Air, payload: &[u8]) {
        self.send_flags(net, air, TCP_PSH | TCP_ACK, payload);
    }

    fn send_fin(&mut self, net: &mut Network, air: &mut Air) {
        self.send_flags(net, air, TCP_FIN | TCP_ACK, &[]);
    }

    fn send_flags(&mut self, net: &mut Network, air: &mut Air, flags: u8, payload: &[u8]) {
        let t = self.t_ms;
        self.t_ms += 4.0;
        deliver_at(
            net,
            air,
            ms(t),
            sta_tcp(
                self.sport,
                HTTP_PORT,
                self.cli_seq,
                self.srv_seq,
                flags,
                5760,
                None,
                payload,
            ),
        );
        self.cli_seq = self
            .cli_seq
            .wrapping_add(payload.len() as u32)
            .wrapping_add(u32::from(flags & TCP_FIN != 0));
        run_step(net, air, ms(t + 3.0));
        self.collect(net, air);
    }

    fn collect(&mut self, net: &mut Network, air: &mut Air) {
        let all = sent_tcp(air);
        let mut need_ack = false;
        for seg in &all[self.seen_segs..] {
            if seg.dport != self.sport {
                continue;
            }
            if seg.flags & TCP_RST != 0 {
                self.srv_rst = true;
            }
            if seg.seq == self.srv_seq {
                if !seg.payload.is_empty() {
                    self.rx_bytes.extend_from_slice(&seg.payload);
                    self.srv_seq = self.srv_seq.wrapping_add(seg.payload.len() as u32);
                    need_ack = true;
                }
                if seg.flags & TCP_FIN != 0 {
                    self.srv_seq = self.srv_seq.wrapping_add(1);
                    self.srv_fin = true;
                    need_ack = true;
                }
            }
        }
        self.seen_segs = all.len();
        if need_ack && !self.srv_rst {
            let t = self.t_ms;
            self.t_ms += 2.0;
            deliver_at(
                net,
                air,
                ms(t),
                sta_tcp(
                    self.sport,
                    HTTP_PORT,
                    self.cli_seq,
                    self.srv_seq,
                    TCP_ACK,
                    5760,
                    None,
                    &[],
                ),
            );
            run_step(net, air, ms(t + 1.0));
            let after = sent_tcp(air);
            if after.len() > self.seen_segs {
                self.collect(net, air);
            }
        }
    }

    fn take_rx(&mut self) -> String {
        String::from_utf8(std::mem::take(&mut self.rx_bytes)).expect("UTF-8 HTTP response")
    }
}

fn associated_open_net(config: Config) -> (Network, Air) {
    let mut net = Network::new(config);
    let mut air = Air::new(Script::default());
    deliver_at(&mut net, &mut air, ms(10.0), common::auth(0, 1));
    deliver_at(
        &mut net,
        &mut air,
        ms(11.0),
        common::assoc(common::SSID, None),
    );
    run_step(&mut net, &mut air, ms(20.0));
    (net, air)
}

#[test]
fn dynamic_hostnames_resolve_via_dns_regardless_of_with_subnet_order() {
    let custom_subnet = Subnet {
        epoch: 1_773_480_360,
        ..Subnet::default()
    };
    let config = Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_dns_name("Mqtt.Orbe.Test")
        .with_http_host(HttpHost::new("Plain.Orbe.Test").route(
            HttpMethod::Get,
            "/",
            HttpRoute::ok("hi"),
        ))
        .with_http_host(HttpHost::tls("Api.Orbe.Test"))
        .with_subnet(custom_subnet)
        .unwrap();

    let (mut net, mut air) = associated_open_net(config);

    for (idx, (name, want_ok)) in [
        ("plain.orbe.test", true),
        ("PLAIN.ORBE.TEST", true),
        ("api.orbe.test", true),
        ("mqtt.orbe.test", true),
        ("pool.ntp.org", true),
        ("unknown.orbe.test", false),
    ]
    .into_iter()
    .enumerate()
    {
        let before = data_sent(&air).len();
        let t = 30.0 + idx as f64 * 5.0;
        let q = lan::dns_query(0x1000 + idx as u16, name, 1);
        deliver_at(&mut net, &mut air, ms(t), clear(STA, BSSID, &q));
        run_step(&mut net, &mut air, ms(t + 3.0));
        let sent = data_sent(&air);
        let (_, _, _, reply) = lan::read_udp(&sent[before].mpdu[24..]);
        let rcode = reply[3] & 0x0f;
        if want_ok {
            assert_eq!(rcode, 0, "expected NOERROR for {name}");
            assert_eq!(&reply[reply.len() - 4..], &ROUTER, "{name}");
        } else {
            assert_eq!(rcode, 3, "expected NXDOMAIN for {name}");
        }
    }
}

#[test]
fn get_post_json_and_head_over_plain_http() {
    let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
    let mut cli = ClientStream::open(&mut net, &mut air, 40001, 25.0);

    cli.send(
        &mut net,
        &mut air,
        b"GET /config?v=2 HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    assert_eq!(
        cli.take_rx(),
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 16\r\nConnection: keep-alive\r\n\r\n{\"interval_s\":5}"
    );
    assert!(!cli.srv_fin);

    cli.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 13\r\n\r\n{\"temp\":25.0}",
    );
    assert_eq!(
        cli.take_rx(),
        "HTTP/1.1 201 Created\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok"
    );

    cli.send(
        &mut net,
        &mut air,
        b"HEAD /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    assert_eq!(
        cli.take_rx(),
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 10\r\nConnection: keep-alive\r\n\r\n"
    );

    let log = net.http_requests();
    assert_eq!(log.len(), 3);
    assert_eq!(
        (
            log[0].scheme,
            log[0].method.as_str(),
            log[0].host.as_str(),
            log[0].path.as_str(),
            log[0].query.as_deref(),
            log[0].status,
            log[0].body.as_slice(),
        ),
        (
            HttpScheme::Http,
            "GET",
            "plain.orbe.test",
            "/config",
            Some("v=2"),
            200,
            &b""[..],
        )
    );
    assert_eq!(log[1].method, "POST");
    assert_eq!(log[1].status, 201);
    assert_eq!(log[1].body_text(), r#"{"temp":25.0}"#);
    assert_eq!(log[2].method, "HEAD");
    assert_eq!(log[2].status, 200);

    let http_rows: Vec<&str> = air
        .rows_seen()
        .into_iter()
        .filter(|r| r.contains(r#""event":"http""#))
        .collect();
    assert_eq!(http_rows.len(), 3);
    assert!(http_rows[1].contains(r#""method":"POST""#));
    assert!(http_rows[1].contains(r#""path":"/readings""#));
    assert!(http_rows[1].contains(r#""status":201"#));
    assert!(http_rows[1].contains(r#""body":"{\"temp\":25.0}""#));
}

#[test]
fn request_split_across_many_segments_one_byte_at_a_time() {
    let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
    let mut cli = ClientStream::open(&mut net, &mut air, 40002, 25.0);

    let req = b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n";
    for &byte in req {
        cli.send(&mut net, &mut air, &[byte]);
    }
    assert_eq!(
        cli.take_rx(),
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 16\r\nConnection: keep-alive\r\n\r\n{\"interval_s\":5}"
    );
    assert_eq!(net.http_requests().len(), 1);
    assert_eq!(net.http_requests()[0].status, 200);
}

#[test]
fn post_body_split_mid_header_at_crlf_boundary_and_mid_body() {
    let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
    let mut cli = ClientStream::open(&mut net, &mut air, 40003, 25.0);

    let parts: &[&[u8]] = &[
        b"PO",
        b"ST /read",
        b"ings HTTP/1.1\r\nHo",
        b"st: plain.orbe.test\r\nContent-Len",
        b"gth: 24\r\nContent-Type: application/json\r\n\r",
        b"\n{\"temp\":",
        b"32.5,\"hum\":",
        b"50.0}",
    ];
    for (i, part) in parts.iter().enumerate() {
        cli.send(&mut net, &mut air, part);
        if i + 1 < parts.len() {
            assert!(
                cli.rx_bytes.is_empty(),
                "must not reply before full body arrives (part {i})"
            );
        }
    }
    assert_eq!(
        cli.take_rx(),
        "HTTP/1.1 201 Created\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok"
    );
    assert_eq!(net.http_requests().len(), 1);
    assert_eq!(
        net.http_requests()[0].body_text(),
        r#"{"temp":32.5,"hum":50.0}"#
    );
}

#[test]
fn back_to_back_and_pipelined_requests_reuse_one_keep_alive_connection() {
    let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
    let mut cli = ClientStream::open(&mut net, &mut air, 40004, 25.0);

    // 1. GET -> 200
    cli.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\nConnection: keep-alive\r\n\r\n",
    );
    assert!(cli.take_rx().starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(!cli.srv_fin);

    // 2. POST -> 201 (split header and body, as Arduino HTTPClient::sendRequest does)
    cli.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 5\r\n\r\n",
    );
    assert!(cli.rx_bytes.is_empty());
    cli.send(&mut net, &mut air, b"12345");
    assert!(cli.take_rx().starts_with("HTTP/1.1 201 Created\r\n"));
    assert!(!cli.srv_fin);

    // 3. Pipelined 404 + 405 in one segment
    cli.send(
        &mut net,
        &mut air,
        concat!(
            "GET /missing HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
            "DELETE /readings HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n"
        )
        .as_bytes(),
    );
    let pipelined = cli.take_rx();
    assert!(
        pipelined.contains("HTTP/1.1 404 Not Found\r\n"),
        "{pipelined}"
    );
    assert!(
        pipelined.contains("HTTP/1.1 405 Method Not Allowed\r\n"),
        "{pipelined}"
    );
    assert!(pipelined.contains("Allow: POST\r\n"), "{pipelined}");
    assert!(!cli.srv_fin);

    // Clean idle close by client gets clean FIN from server (no 400 error).
    cli.send_fin(&mut net, &mut air);
    assert!(cli.rx_bytes.is_empty());
    assert!(cli.srv_fin);

    let statuses: Vec<u16> = net.http_requests().iter().map(|r| r.status).collect();
    assert_eq!(statuses, [200, 201, 404, 405]);
}

#[test]
fn connection_close_and_http10_close_after_response() {
    let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));

    // HTTP/1.1 with Connection: close -> server responds Connection: close and sends FIN.
    let mut cli1 = ClientStream::open(&mut net, &mut air, 40010, 25.0);
    cli1.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\nConnection: close\r\n\r\n",
    );
    let resp1 = cli1.take_rx();
    assert!(resp1.contains("Connection: close\r\n"), "{resp1}");
    assert!(resp1.ends_with(r#"{"interval_s":5}"#), "{resp1}");
    assert!(cli1.srv_fin, "server must send FIN on Connection: close");

    // HTTP/1.0 without Connection: keep-alive -> defaults to close.
    let mut cli2 = ClientStream::open(&mut net, &mut air, 40011, 80.0);
    cli2.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.0\r\nHost: plain.orbe.test\r\n\r\n",
    );
    let resp2 = cli2.take_rx();
    assert!(resp2.contains("Connection: close\r\n"), "{resp2}");
    assert!(cli2.srv_fin, "HTTP/1.0 without keep-alive must close");

    // HTTP/1.0 with Connection: keep-alive -> stays open.
    let mut cli3 = ClientStream::open(&mut net, &mut air, 40012, 130.0);
    cli3.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.0\r\nHost: plain.orbe.test\r\nConnection: keep-alive\r\n\r\n",
    );
    let resp3 = cli3.take_rx();
    assert!(resp3.contains("Connection: keep-alive\r\n"), "{resp3}");
    assert!(!cli3.srv_fin);
}

#[test]
fn host_routing_404_405_and_tls_only_host_isolation() {
    // 1. Mixed plain + TLS hosts: port 80 serves plain hosts only; TLS host gets 404 on port 80.
    let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
    let mut cli = ClientStream::open(&mut net, &mut air, 40020, 25.0);

    // Case-insensitive Host with default :80 stripped -> 200 on second virtual host.
    cli.send(
        &mut net,
        &mut air,
        b"POST /echo HTTP/1.1\r\nHost: OTHER.ORBE.TEST:80\r\nContent-Length: 4\r\n\r\nping",
    );
    assert!(cli.take_rx().ends_with("\r\n\r\naccepted"));

    // Non-default port in Host does not match -> 404.
    cli.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test:8080\r\n\r\n",
    );
    assert!(cli.take_rx().starts_with("HTTP/1.1 404 Not Found\r\n"));

    // TLS-only host on port 80 -> 404 (not served on plain HTTP).
    cli.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.1\r\nHost: api.orbe.test\r\nContent-Length: 2\r\n\r\nhi",
    );
    assert!(cli.take_rx().starts_with("HTTP/1.1 404 Not Found\r\n"));

    // Known path with wrong method -> 405 with deterministic Allow header.
    cli.send(
        &mut net,
        &mut air,
        b"PUT /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    let r405 = cli.take_rx();
    assert!(
        r405.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"),
        "{r405}"
    );
    assert!(r405.contains("Allow: GET, HEAD\r\n"), "{r405}");

    // 2. TLS-only config (no plain hosts at all): port 80 is closed and refuses SYN with RST+ACK.
    let tls_only = Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_http_host(HttpHost::tls("api.orbe.test").route(
            HttpMethod::Get,
            "/",
            HttpRoute::ok("tls"),
        ));
    let (mut tls_net, mut tls_air) = associated_open_net(tls_only);
    deliver_at(
        &mut tls_net,
        &mut tls_air,
        ms(30.0),
        sta_tcp(41000, HTTP_PORT, 500, 0, TCP_SYN, 5760, Some(1436), &[]),
    );
    run_step(&mut tls_net, &mut tls_air, ms(35.0));
    let segs = sent_tcp(&tls_air);
    assert_eq!(segs.len(), 1);
    assert_eq!(segs[0].flags, TCP_RST | TCP_ACK);
}

#[test]
fn malformed_and_unsupported_requests_return_400_or_501_and_never_panic() {
    let cases: &[(&str, &[u8], u16)] = &[
        ("bad request line", b"GARBAGE\r\n\r\n", 400),
        ("incomplete request line", b"GET\r\n\r\n", 400),
        (
            "non-origin target",
            b"GET relative/path HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
            400,
        ),
        ("http2 preface", b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n", 400),
        ("missing host on 1.1", b"GET /config HTTP/1.1\r\n\r\n", 400),
        (
            "duplicate host",
            b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\nHost: other.orbe.test\r\n\r\n",
            400,
        ),
        (
            "invalid host port",
            b"GET /config HTTP/1.1\r\nHost: plain.orbe.test:abc\r\n\r\n",
            400,
        ),
        (
            "non-numeric content-length",
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: nope\r\n\r\n",
            400,
        ),
        (
            "negative content-length",
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: -5\r\n\r\n",
            400,
        ),
        (
            "conflicting content-length headers",
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 5\r\nContent-Length: 10\r\n\r\n12345",
            400,
        ),
        (
            "conflicting comma content-length",
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 5, 10\r\n\r\n12345",
            400,
        ),
        (
            "oversized content-length",
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 999999\r\n\r\n",
            400,
        ),
        (
            "transfer-encoding chunked",
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            501,
        ),
        (
            "transfer-encoding gzip",
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nTransfer-Encoding: gzip\r\n\r\n",
            501,
        ),
        (
            "transfer-encoding with content-length",
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n",
            400,
        ),
        (
            "content-encoding gzip",
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Encoding: gzip\r\nContent-Length: 2\r\n\r\nhi",
            501,
        ),
    ];

    for (idx, (label, raw, want_status)) in cases.iter().enumerate() {
        let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
        let mut cli = ClientStream::open(&mut net, &mut air, 42000 + idx as u16, 25.0);
        cli.send(&mut net, &mut air, raw);
        let resp = cli.take_rx();
        let prefix = format!("HTTP/1.1 {want_status} ");
        assert!(resp.starts_with(&prefix), "{label}: got {resp:?}");
        assert!(resp.contains("Connection: close\r\n"), "{label}: {resp:?}");
        assert!(cli.srv_fin, "{label}: server must close connection");
        assert!(
            net.http_requests().is_empty(),
            "{label}: protocol errors must not log completed requests"
        );
    }

    // Oversized headers (> MAX_HEADER_BYTES) streamed across segments -> 400 + FIN.
    {
        let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
        let mut cli = ClientStream::open(&mut net, &mut air, 42100, 25.0);
        let mut big = b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\nX-Pad: ".to_vec();
        big.resize(MAX_HEADER_BYTES + 128, b'a');
        for chunk in big.chunks(1400) {
            cli.send(&mut net, &mut air, chunk);
            if cli.srv_fin {
                break;
            }
        }
        let resp = cli.take_rx();
        assert!(resp.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{resp:?}");
        assert!(cli.srv_fin);
    }

    // Too many headers (> MAX_HEADERS) -> 400 + FIN.
    {
        let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
        let mut cli = ClientStream::open(&mut net, &mut air, 42101, 25.0);
        let mut many = String::from("GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n");
        for i in 0..=MAX_HEADERS {
            many.push_str(&format!("X-H{i}: v\r\n"));
        }
        many.push_str("\r\n");
        for chunk in many.as_bytes().chunks(1400) {
            cli.send(&mut net, &mut air, chunk);
            if cli.srv_fin {
                break;
            }
        }
        let resp = cli.take_rx();
        assert!(resp.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{resp:?}");
        assert!(cli.srv_fin);
    }

    // Content-Length mismatch: fewer body bytes than declared, followed by peer FIN -> 400 + FIN.
    {
        let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
        let mut cli = ClientStream::open(&mut net, &mut air, 42102, 25.0);
        cli.send(
            &mut net,
            &mut air,
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 20\r\n\r\nshort",
        );
        assert!(cli.rx_bytes.is_empty());
        cli.send_fin(&mut net, &mut air);
        let resp = cli.take_rx();
        assert!(resp.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{resp:?}");
        assert!(cli.srv_fin);
    }

    // Partial headers followed by peer FIN -> 400 + FIN.
    {
        let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
        let mut cli = ClientStream::open(&mut net, &mut air, 42103, 25.0);
        cli.send(&mut net, &mut air, b"GET /config HTTP/1.1\r\nHost: plain");
        assert!(cli.rx_bytes.is_empty());
        cli.send_fin(&mut net, &mut air);
        let resp = cli.take_rx();
        assert!(resp.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{resp:?}");
        assert!(cli.srv_fin);
    }

    // Randomized corruption fuzzing over port 80 must never panic.
    let corpus: &[&[u8]] = &[
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 6\r\n\r\nabcdef",
    ];
    let mut rng = Rng(0x7a11_cafe_babe_0001);
    for iter in 0..64u16 {
        let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
        let mut cli = ClientStream::open(&mut net, &mut air, 43000 + iter, 25.0);
        let mut buf = corpus[(rng.below(corpus.len() as u64)) as usize].to_vec();
        for _ in 0..1 + rng.below(5) {
            let k = rng.below(buf.len() as u64) as usize;
            buf[k] ^= 1 << rng.below(8);
        }
        let cut = rng.below(buf.len() as u64 + 1) as usize;
        buf.truncate(cut);
        if !buf.is_empty() {
            cli.send(&mut net, &mut air, &buf);
        }
        cli.send_fin(&mut net, &mut air);
    }
}

/// Builds a WPA2-PSK script covering join, DNS lookup of `plain.orbe.test`, TCP handshake on
/// port 80, a keep-alive GET, a split POST (mid-header + mid-body), and a Connection: close GET.
fn wpa2_http_script() -> (Script, Time) {
    let sta = Supplicant::new(PASSPHRASE);
    let mut pn = 0u64;
    let mut seal = |msdu: &[u8]| {
        pn += 1;
        sta.sealed(&ANONCE, pn, BSSID, msdu)
    };

    let script = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(20.0), common::assoc_ccmp())
        .send(ms(30.0), sta.message_2(&ANONCE, 0, &common::RSN_PSK))
        .send(ms(40.0), sta.message_4(&ANONCE, 1));

    // DNS query for plain.orbe.test at 50 ms.
    let dns_q = lan::dns_query(0x5555, "plain.orbe.test", 1);
    let mut script = script.send(ms(50.0), seal(&dns_q));

    let sport = 45000u16;
    let cli_isn = 0x3344_5566u32;
    let syn = lan::tcp(
        LEASE,
        sport,
        ROUTER,
        HTTP_PORT,
        cli_isn,
        0,
        TCP_SYN,
        5760,
        Some(1436),
        &[],
    );
    let syn_mpdu = seal(&syn);
    let probe_script = script.clone().send(ms(60.0), syn_mpdu.clone());
    let mut probe_air = Air::new(probe_script);
    let mut probe_net = wpa2_http_net();
    probe_air.run_through(&mut probe_net, ms(68.0));

    let srv_isn = data_sent(&probe_air)
        .into_iter()
        .filter_map(|f| {
            let (_, msdu) = sta.open(&ANONCE, &f.mpdu)?;
            if msdu.len() >= 28 && msdu[6..8] == [0x08, 0x00] && msdu[8 + 9] == 6 {
                Some(lan::read_tcp(&msdu))
            } else {
                None
            }
        })
        .find(|seg| seg.flags == TCP_SYN | TCP_ACK)
        .expect("SYN+ACK")
        .seq;

    let mut cli_seq = cli_isn.wrapping_add(1);
    let mut srv_seq = srv_isn.wrapping_add(1);

    let mut push_seg = |s: &mut Script, t: f64, flags: u8, payload: &[u8], srv_ack_seq: u32| {
        let seg = lan::tcp(
            LEASE,
            sport,
            ROUTER,
            HTTP_PORT,
            cli_seq,
            srv_ack_seq,
            flags,
            5760,
            None,
            payload,
        );
        cli_seq = cli_seq
            .wrapping_add(payload.len() as u32)
            .wrapping_add(u32::from(flags & TCP_FIN != 0));
        *s = std::mem::take(s).send(ms(t), seal(&seg));
    };

    // Complete handshake.
    script = script.send(ms(60.0), syn_mpdu);
    push_seg(&mut script, 70.0, TCP_ACK, &[], srv_seq);

    // Request 1: GET /config (keep-alive).
    push_seg(
        &mut script,
        75.0,
        TCP_PSH | TCP_ACK,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        srv_seq,
    );
    let r1_len =
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 16\r\nConnection: keep-alive\r\n\r\n{\"interval_s\":5}"
            .len() as u32;
    srv_seq = srv_seq.wrapping_add(r1_len);

    // Request 2: POST /readings split mid-header and mid-body.
    push_seg(
        &mut script,
        85.0,
        TCP_PSH | TCP_ACK,
        b"POST /readings HTTP/1.1\r\nHost: plain.or",
        srv_seq,
    );
    push_seg(
        &mut script,
        90.0,
        TCP_PSH | TCP_ACK,
        b"be.test\r\nContent-Length: 13\r\n\r\n{\"temp\":",
        srv_seq,
    );
    push_seg(&mut script, 95.0, TCP_PSH | TCP_ACK, b"25.0}", srv_seq);
    let r2_len =
        "HTTP/1.1 201 Created\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok"
            .len() as u32;
    srv_seq = srv_seq.wrapping_add(r2_len);

    // Request 3: GET /missing with Connection: close.
    push_seg(
        &mut script,
        105.0,
        TCP_PSH | TCP_ACK,
        b"GET /missing HTTP/1.1\r\nHost: plain.orbe.test\r\nConnection: close\r\n\r\n",
        srv_seq,
    );
    let r3_len =
        "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot Found"
            .len() as u32;
    srv_seq = srv_seq.wrapping_add(r3_len + 1); // +1 for server FIN
    push_seg(&mut script, 115.0, TCP_FIN | TCP_ACK, &[], srv_seq);

    (script, ms(130.0))
}

fn wpa2_http_net() -> Network {
    Network::new(
        base_http_config(Security::Wpa2Psk {
            passphrase: PASSPHRASE,
        })
        .with_counter(ANONCE),
    )
}

fn random_limit(rng: &mut Rng, from: Time, to: Time) -> Option<Time> {
    let span = to.as_ps() - from.as_ps();
    if span < 2 || rng.below(8) == 0 {
        return None;
    }
    let reach = 1u64 << rng.below(40);
    Some(Time::from_ps(
        from.as_ps() + 1 + rng.below(reach.min(span - 1)),
    ))
}

#[test]
fn split_schedule_and_clone_rewind_determinism_byte_for_byte() {
    let (script, until) = wpa2_http_script();

    // Whole run.
    let mut want_air = Air::new(script.clone());
    let mut want_net = wpa2_http_net();
    want_air.run_through(&mut want_net, until);

    assert_eq!(want_net.http_requests().len(), 3);
    assert_eq!(want_net.http_requests()[0].status, 200);
    assert_eq!(want_net.http_requests()[1].status, 201);
    assert_eq!(want_net.http_requests()[1].body_text(), r#"{"temp":25.0}"#);
    assert_eq!(want_net.http_requests()[2].status, 404);
    assert!(
        want_air
            .rows_seen()
            .iter()
            .all(|r| !r.contains(r#""lost""#) && !r.contains(r#""dropped""#)),
        "expected no lost or dropped frames: {:?}",
        want_air.rows_seen()
    );

    // 1. Random split schedules must match byte for byte.
    for seed in 1..=32u64 {
        let mut air = Air::new(script.clone());
        let mut net = wpa2_http_net();
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        air.run(&mut net, until, &mut |from, to| {
            random_limit(&mut rng, from, to)
        });
        assert_eq!(air.seen, want_air.seen, "split seed {seed}");
        assert_eq!(net, want_net, "split seed {seed}");
        assert_eq!(
            net.http_requests(),
            want_net.http_requests(),
            "split seed {seed}"
        );
    }

    // 2. Clone + rewind checkpoints mid-handshake, mid-header, mid-body, and between requests.
    for cut_ms in [51.0, 62.0, 76.0, 86.0, 91.0, 96.0, 106.0, 116.0] {
        let cut = ms(cut_ms);
        let mut air = Air::new(script.clone());
        let mut net = wpa2_http_net();
        air.run_through(&mut net, cut);

        // Save checkpoint, run original ahead (mutating buffers/logs/TCP), then rewind via clone!
        let ckpt_air = air.clone();
        let ckpt_net = net.clone();

        air.run_through(&mut net, until);
        assert_eq!(air.seen, want_air.seen, "original past {cut_ms} ms");
        assert_eq!(net, want_net, "original past {cut_ms} ms");

        let mut rewound_air = ckpt_air;
        let mut rewound_net = ckpt_net;
        rewound_air.run_through(&mut rewound_net, until);
        assert_eq!(rewound_air.seen, want_air.seen, "rewound from {cut_ms} ms");
        assert_eq!(rewound_net, want_net, "rewound from {cut_ms} ms");
        assert_eq!(
            rewound_net.http_requests(),
            want_net.http_requests(),
            "rewound from {cut_ms} ms"
        );
    }
}
