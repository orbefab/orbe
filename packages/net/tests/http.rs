//! Deterministic HTTP/1.1 responder over the 802.11 air: dynamic DNS resolution, port 80
//! listener on top of server TCP, multi-segment and single-byte buffering, split POST headers
//! and bodies, origin-form and absolute-form targets, `Expect: 100-continue` and `417`,
//! keep-alive reuse and idle timeout, `Connection: close`, `Host` virtual hosting, 404/405,
//! request timeout (408), malformed and unsupported request handling (400/501), and split +
//! `Clone`-rewind determinism.

mod common;

use common::lan::{self, LEASE, ROUTER, TCP_ACK, TCP_FIN, TCP_PSH, TCP_RST, TCP_SYN, TcpSegment};
use common::{
    ANONCE, Air, BSSID, PASSPHRASE, Rng, STA, Script, Seen, Supplicant, clear, data_sent, ms,
};
use orbe_model::Time;
use orbe_net::{
    Config, HTTP_PORT, HttpHost, HttpMethod, HttpRoute, HttpScheme, KEEPALIVE_TIMEOUT_PS,
    MAX_BODY_BYTES, MAX_HEADER_BYTES, MAX_HEADERS, Network, REQUEST_TIMEOUT_PS, Security, Subnet,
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
        .unwrap()
        .with_http_host(HttpHost::new("other.orbe.test").route(
            HttpMethod::Post,
            "/echo",
            HttpRoute::ok("accepted"),
        ))
        .unwrap()
        .with_http_host(HttpHost::tls("api.orbe.test").route(
            HttpMethod::Post,
            "/readings",
            HttpRoute::text(201, "tls-ok"),
        ))
        .unwrap()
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
    wnd: u16,
    ack_wnd: u16,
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
            wnd: 5760,
            ack_wnd: 5760,
        }
    }

    fn send(&mut self, net: &mut Network, air: &mut Air, payload: &[u8]) {
        self.send_flags(net, air, TCP_PSH | TCP_ACK, payload);
    }

    fn send_fin(&mut self, net: &mut Network, air: &mut Air) {
        self.send_flags(net, air, TCP_FIN | TCP_ACK, &[]);
    }

    fn send_fin_with(&mut self, net: &mut Network, air: &mut Air, payload: &[u8]) {
        self.send_flags(net, air, TCP_PSH | TCP_FIN | TCP_ACK, payload);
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
                self.wnd,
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

    fn advance(&mut self, net: &mut Network, air: &mut Air, by_ms: f64) {
        let t = self.t_ms + by_ms;
        self.t_ms = t;
        run_step(net, air, ms(t));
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
                    self.ack_wnd,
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

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.rx_bytes).into_owned()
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
        .unwrap()
        .with_http_host(HttpHost::tls("Api.Orbe.Test"))
        .unwrap()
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
    // 1. Mixed plain + TLS hosts: port 80 serves plain hosts only; TLS host gets a reset there.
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

    // A TLS-only host on port 80 is served on port 443 alone, so its request gets a reset as
    // soon as its headers name it, with no answer and no record.
    let records = net.http_requests().len();
    cli.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.1\r\nHost: api.orbe.test\r\nContent-Length: 2\r\n\r\nhi",
    );
    assert!(cli.srv_rst);
    assert!(cli.take_rx().is_empty());
    assert_eq!(net.http_requests().len(), records);

    // 2. TLS-only config (no plain hosts at all): port 80 is closed and refuses SYN with RST+ACK.
    let tls_only = Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_http_host(HttpHost::tls("api.orbe.test").route(
            HttpMethod::Get,
            "/",
            HttpRoute::ok("tls"),
        ))
        .unwrap();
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
fn plain_exchange_before_a_tls_host_request_is_kept_however_the_stream_splits() {
    // A plain request answered on port 80 stays answered and recorded when the next request on
    // the same connection names a TLS-only host and gets the reset, whether both requests share
    // a segment or not.
    let plain = &b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n"[..];
    let tls = &b"POST /readings HTTP/1.1\r\nHost: api.orbe.test\r\nContent-Length: 2\r\n\r\nhi"[..];
    let joined = [plain, tls].concat();
    let mut seen = Vec::new();
    for chunks in [vec![&joined[..]], vec![plain, tls]] {
        let (mut net, mut air) = associated_open_net(base_http_config(Security::Open));
        let mut cli = ClientStream::open(&mut net, &mut air, 40090, 25.0);
        for chunk in &chunks {
            cli.send(&mut net, &mut air, chunk);
        }
        assert!(cli.srv_rst, "the TLS-host request must get a reset");
        let rx = cli.take_rx();
        assert!(rx.starts_with("HTTP/1.1 200 OK\r\n"), "{rx}");
        let log: Vec<(String, String, String, u16)> = net
            .http_requests()
            .iter()
            .map(|r| (r.method.clone(), r.host.clone(), r.path.clone(), r.status))
            .collect();
        let rows = air
            .rows_seen()
            .into_iter()
            .filter(|r| r.contains(r#""event":"http""#))
            .count();
        seen.push((rx, log, rows));
    }
    assert_eq!(
        seen[0].1,
        [(
            "GET".to_string(),
            "plain.orbe.test".to_string(),
            "/config".to_string(),
            200
        )]
    );
    assert_eq!(seen[0].2, 1);
    assert_eq!(
        seen[0], seen[1],
        "what is answered and recorded depends on the split"
    );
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

fn extended_http_config() -> Config {
    Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_http_host(
            HttpHost::new("plain.orbe.test")
                .route(HttpMethod::Get, "/", HttpRoute::ok("root"))
                .route(
                    HttpMethod::Get,
                    "/config",
                    HttpRoute::ok_json(r#"{"interval_s":5}"#),
                )
                .route(HttpMethod::Head, "/config", HttpRoute::ok("head-sized"))
                .route(HttpMethod::Post, "/readings", HttpRoute::text(201, "ok"))
                .route(HttpMethod::Put, "/readings", HttpRoute::text(204, ""))
                .route(HttpMethod::Get, "/a%20b", HttpRoute::ok("encoded"))
                .route(HttpMethod::Get, "/empty", HttpRoute::empty(200))
                .route(HttpMethod::Get, "/cafe", HttpRoute::text(200, "caf\u{e9}"))
                .route(HttpMethod::Delete, "/readings", HttpRoute::empty(200))
                .route(
                    HttpMethod::Patch,
                    "/readings",
                    HttpRoute::text(200, "patched"),
                ),
        )
        .unwrap()
        .with_http_host(HttpHost::new("192.168.4.1").route(
            HttpMethod::Get,
            "/ip",
            HttpRoute::ok("ip-ok"),
        ))
        .unwrap()
        .with_http_host(HttpHost::tls("api.orbe.test").route(
            HttpMethod::Get,
            "/",
            HttpRoute::ok("tls"),
        ))
        .unwrap()
}

fn associated_extended() -> (Network, Air) {
    associated_open_net(extended_http_config())
}

struct ParsedMsg {
    status: u16,
    reason: String,
    content_length: Option<usize>,
    connection: String,
    allow: Option<String>,
    content_type: Option<String>,
    body: Vec<u8>,
}

fn parse_msgs(buf: &[u8]) -> Result<Vec<ParsedMsg>, String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < buf.len() {
        let rest = &buf[i..];
        let Some(end) = rest.windows(4).position(|w| w == b"\r\n\r\n") else {
            return Err(format!("unterminated headers at {i}: {rest:?}"));
        };
        let head = std::str::from_utf8(&rest[..end]).map_err(|e| e.to_string())?;
        let mut lines = head.split("\r\n");
        let status_line = lines.next().ok_or("empty status")?;
        let mut parts = status_line.splitn(3, ' ');
        let version = parts.next().unwrap_or("");
        let code = parts.next().unwrap_or("");
        let reason = parts.next().unwrap_or("").to_string();
        if version != "HTTP/1.1" || code.len() != 3 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("bad status line {status_line:?}"));
        }
        let status: u16 = code.parse().unwrap();
        let mut content_length = None;
        let mut connection = String::new();
        let mut allow = None;
        let mut content_type = None;
        for line in lines {
            let Some((n, v)) = line.split_once(':') else {
                return Err(format!("header without colon: {line:?}"));
            };
            let v = v.trim();
            if n.eq_ignore_ascii_case("content-length") {
                content_length = Some(v.parse::<usize>().map_err(|e| e.to_string())?);
            } else if n.eq_ignore_ascii_case("connection") {
                connection = v.to_string();
            } else if n.eq_ignore_ascii_case("allow") {
                allow = Some(v.to_string());
            } else if n.eq_ignore_ascii_case("content-type") {
                content_type = Some(v.to_string());
            }
        }
        let body_at = i + end + 4;
        let no_body = (100..200).contains(&status) || status == 204;
        let blen = if no_body {
            0
        } else {
            content_length.ok_or_else(|| format!("missing Content-Length in {status_line}"))?
        };
        if body_at + blen > buf.len() {
            return Err(format!(
                "short body for {status}: need {blen} have {} in {buf:?}",
                buf.len() - body_at
            ));
        }
        let body = buf[body_at..body_at + blen].to_vec();
        out.push(ParsedMsg {
            status,
            reason,
            content_length,
            connection,
            allow,
            content_type,
            body,
        });
        i = body_at + blen;
    }
    Ok(out)
}

/// Models what Arduino-ESP32 `HTTPClient::handleHeaderResponse` plus `getString` parses.
fn httpclient_view(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
        return format!("HTTPClient: no header end in {raw:?}");
    };
    let head = &raw[..end];
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut can_reuse = true;
    if first.starts_with("HTTP/1.") {
        let b = first.as_bytes();
        can_reuse = b.get(7).copied().unwrap_or(b'?') != b'0';
    }
    let code_pos = first.find(' ').map_or(0, |p| p + 1);
    let code_end = first[code_pos..]
        .find(' ')
        .map_or(first.len(), |p| code_pos + p);
    let code = arduino_to_int(&first[code_pos..code_end]);
    let mut size: i32 = -1;
    let mut te = String::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let colon = trimmed.find(':');
        if colon.unwrap_or(usize::MAX) == 0 {
            continue;
        }
        let (name, value) = match colon {
            Some(i) => (&trimmed[..i], trimmed[i + 1..].trim()),
            None => (trimmed, trimmed),
        };
        if name.eq_ignore_ascii_case("Content-Length") {
            size = arduino_to_int(value) as i32;
        }
        if can_reuse && name.eq_ignore_ascii_case("Connection") {
            let has_close = value.contains("close");
            let has_ka = value.contains("keep-alive");
            if has_close && !has_ka {
                can_reuse = false;
            }
        }
        if name.eq_ignore_ascii_case("Transfer-Encoding") {
            te = value.to_string();
        }
    }
    let body = &bytes[end + 4..];
    let getstring = if size > 0 {
        let n = size as usize;
        if body.len() < n {
            format!("SHORT body {} < {n}", body.len())
        } else {
            format!("{:?}", String::from_utf8_lossy(&body[..n]))
        }
    } else if size == 0 {
        "\"\" (size 0, getString reads nothing)".to_string()
    } else {
        "size -1, getString reads until FIN".to_string()
    };
    let te_note = if te.is_empty() || te.eq_ignore_ascii_case("identity") {
        "identity".to_string()
    } else if te.eq_ignore_ascii_case("chunked") {
        "CHUNKED (HTTPClient sets HTTPC_TE_CHUNKED)".to_string()
    } else {
        format!("HTTPC_ERROR_ENCODING for {te:?}")
    };
    format!(
        "HTTPClient code={code} size={size} reuse={can_reuse} te={te_note} getString={getstring} reason-line={first:?}"
    )
}

fn arduino_to_int(s: &str) -> i64 {
    let s = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let (sign, rest) = if let Some(r) = s.strip_prefix('+') {
        (1, r)
    } else if let Some(r) = s.strip_prefix('-') {
        (-1, r)
    } else {
        (1, s)
    };
    let mut n = 0i64;
    for c in rest.bytes() {
        if !c.is_ascii_digit() {
            break;
        }
        n = n.saturating_mul(10).saturating_add(i64::from(c - b'0'));
    }
    sign * n
}

fn expect_one(raw: &str, status: u16, connection: &str, body: &[u8]) -> ParsedMsg {
    let msgs = parse_msgs(raw.as_bytes())
        .unwrap_or_else(|e| panic!("{e}\nraw={raw:?}\n{}", httpclient_view(raw)));
    assert_eq!(
        msgs.len(),
        1,
        "expected one response, got {}\nraw={raw:?}\n{}",
        msgs.len(),
        httpclient_view(raw)
    );
    let m = msgs.into_iter().next().unwrap();
    assert_eq!(m.status, status, "{raw}\n{}", httpclient_view(raw));
    assert_eq!(m.connection, connection, "{raw}");
    assert_eq!(m.body, body, "{raw}");
    if let Some(cl) = m.content_length {
        assert_eq!(
            cl,
            body.len(),
            "Content-Length {cl} != body {} in {raw}",
            body.len()
        );
    }
    m
}

#[test]
fn absolute_form_is_accepted_and_routed() {
    // RFC 9112 3.2.2 & RFC 9110 7.2: accept absolute-form and use the URI authority over Host.
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44001, 25.0);
    cli.send(
        &mut net,
        &mut air,
        b"GET http://plain.orbe.test/config?v=2 HTTP/1.1\r\nHost: other.example\r\n\r\n",
    );
    let raw = cli.take_rx();
    expect_one(&raw, 200, "keep-alive", br#"{"interval_s":5}"#);
    assert!(!cli.srv_fin);
    let rec = &net.http_requests()[0];
    assert_eq!(rec.host, "plain.orbe.test");
    assert_eq!(rec.path, "/config");
    assert_eq!(rec.query.as_deref(), Some("v=2"));

    // Case-insensitive scheme and default :80 port normalization, empty path -> "/".
    cli.send(
        &mut net,
        &mut air,
        b"GET HTTP://PLAIN.ORBE.TEST:80?k=1 HTTP/1.1\r\nHost: wrong.example\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "keep-alive", b"root");
    assert_eq!(net.http_requests()[1].host, "plain.orbe.test");
    assert_eq!(net.http_requests()[1].path, "/");
    assert_eq!(net.http_requests()[1].query.as_deref(), Some("k=1"));

    // Empty port uses the scheme default (RFC 3986 3.2.3 / RFC 9110 4.2.3).
    cli.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test:\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "keep-alive", br#"{"interval_s":5}"#);
    assert_eq!(net.http_requests()[2].host, "plain.orbe.test");

    cli.send(
        &mut net,
        &mut air,
        b"GET http://plain.orbe.test:/config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "keep-alive", br#"{"interval_s":5}"#);
    assert_eq!(net.http_requests()[3].host, "plain.orbe.test");

    // Non-default port in target authority overrides Host and does not match port 80 vhost.
    cli.send(
        &mut net,
        &mut air,
        b"GET http://plain.orbe.test:8080/config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 404, "keep-alive", b"Not Found");

    // HTTP/1.0 absolute-form without Host uses the URI authority and closes.
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44002, 25.0);
    cli.send(
        &mut net,
        &mut air,
        b"GET http://plain.orbe.test/config HTTP/1.0\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "close", br#"{"interval_s":5}"#);
    assert!(cli.srv_fin);

    // Invalid absolute-form targets, empty-host port, IPv6 literals, and missing Host on HTTP/1.1 get 400 + close.
    for (idx, bad) in [
        &b"GET http://plain.orbe.test/config HTTP/1.1\r\n\r\n"[..],
        b"GET https://plain.orbe.test/config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        b"GET https://api.orbe.test/ HTTP/1.1\r\nHost: api.orbe.test\r\n\r\n",
        b"GET ftp://plain.orbe.test/config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        b"GET http://user@plain.orbe.test/config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        b"GET http:///config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        b"GET http://plain.orbe.test/config#frag HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        b"GET /config HTTP/1.1\r\nHost: :\r\n\r\n",
        b"GET /config HTTP/1.1\r\nHost: [::1]:80\r\n\r\n",
        b"GET http://[::1]/config HTTP/1.1\r\nHost: [::1]\r\n\r\n",
    ]
    .into_iter()
    .enumerate()
    {
        let (mut net, mut air) = associated_extended();
        let mut cli = ClientStream::open(&mut net, &mut air, 44003 + idx as u16, 25.0);
        cli.send(&mut net, &mut air, bad);
        expect_one(&cli.take_rx(), 400, "close", b"Bad Request");
        assert!(cli.srv_fin);
    }
}

#[test]
fn expect_100_continue_and_417_follow_rfc_9110() {
    // 1. Matched route with unsent body -> interim 100 Continue, then body -> 201 Created.
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44030, 25.0);
    cli.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n",
    );
    let early = cli.take_rx();
    assert_eq!(early, "HTTP/1.1 100 Continue\r\n\r\n");
    assert!(!cli.srv_fin);
    cli.send(&mut net, &mut air, b"hello");
    expect_one(&cli.take_rx(), 201, "keep-alive", b"ok");
    assert!(!cli.srv_fin);
    assert_eq!(net.http_requests()[0].body, b"hello");

    // Case-insensitive token on the same reused keep-alive connection.
    cli.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 3\r\nExpect: 100-CONTINUE\r\n\r\n",
    );
    assert_eq!(cli.take_rx(), "HTTP/1.1 100 Continue\r\n\r\n");
    cli.send(&mut net, &mut air, b"abc");
    expect_one(&cli.take_rx(), 201, "keep-alive", b"ok");
    assert_eq!(net.http_requests()[1].body, b"abc");

    // Body already sent in the same segment omits 100 Continue and answers 201 directly.
    cli.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 2\r\nExpect: 100-continue\r\n\r\nhi",
    );
    expect_one(&cli.take_rx(), 201, "keep-alive", b"ok");
    assert_eq!(net.http_requests()[2].body, b"hi");

    // Empty Expect list elements are ignored (RFC 9110 5.6.1.2).
    for (expect_hdr, body_chunk) in [
        ("100-continue,", b"wxyz"),
        (", 100-continue", b"1234"),
        (", 100-CONTINUE , 100-continue ,", b"5678"),
    ] {
        let req = format!(
            "POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 4\r\nExpect: {expect_hdr}\r\n\r\n"
        );
        cli.send(&mut net, &mut air, req.as_bytes());
        assert_eq!(
            cli.take_rx(),
            "HTTP/1.1 100 Continue\r\n\r\n",
            "{expect_hdr}"
        );
        cli.send(&mut net, &mut air, body_chunk);
        expect_one(&cli.take_rx(), 201, "keep-alive", b"ok");
        assert!(!cli.srv_fin);
    }

    cli.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\nExpect:\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "keep-alive", br#"{"interval_s":5}"#);

    cli.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 4\r\nExpect: , , \r\n\r\n",
    );
    assert!(
        cli.rx_bytes.is_empty(),
        "empty Expect list must not send 100 Continue"
    );
    cli.send(&mut net, &mut air, b"abcd");
    expect_one(&cli.take_rx(), 201, "keep-alive", b"ok");

    // 2. Final error responses (404, 405, 400 body limit) go straight out without 100 Continue
    //    and close the connection so framing cannot desynchronize.
    for (sport, req, want_status, want_body, want_allow) in [
        (
            44031u16,
            &b"POST /missing HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n"[..],
            404u16,
            &b"Not Found"[..],
            None,
        ),
        (
            44032,
            b"PUT /config HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n",
            405,
            b"Method Not Allowed",
            Some("GET, HEAD"),
        ),
        (
            44033,
            b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 999999\r\nExpect: 100-continue\r\n\r\n",
            400,
            b"Bad Request",
            None,
        ),
    ] {
        let (mut net, mut air) = associated_extended();
        let mut cli = ClientStream::open(&mut net, &mut air, sport, 25.0);
        cli.send(&mut net, &mut air, req);
        let raw = cli.take_rx();
        assert!(!raw.contains("100 Continue"), "{raw:?}");
        let m = expect_one(&raw, want_status, "close", want_body);
        assert_eq!(m.allow.as_deref(), want_allow);
        assert!(cli.srv_fin);
    }

    // 3. Unknown Expect token (alone or in a list) -> 417 Expectation Failed + close.
    for (idx, bad) in [
        &b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 5\r\nExpect: unknown\r\n\r\n"[..],
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 5\r\nExpect: 100-continue, other\r\n\r\n",
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 5\r\nExpect: , other\r\n\r\n",
    ]
    .into_iter()
    .enumerate()
    {
        let (mut net, mut air) = associated_extended();
        let mut cli = ClientStream::open(&mut net, &mut air, 44034 + idx as u16, 25.0);
        cli.send(&mut net, &mut air, bad);
        expect_one(&cli.take_rx(), 417, "close", b"Expectation Failed");
        assert!(cli.srv_fin);
        assert!(net.http_requests().is_empty());
    }

    // 4. HTTP/1.0 ignores Expect: 100-continue (RFC 9110 10.1.1).
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44038, 25.0);
    cli.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.0\r\nHost: plain.orbe.test\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n",
    );
    assert!(cli.rx_bytes.is_empty());
    cli.send(&mut net, &mut air, b"hello");
    expect_one(&cli.take_rx(), 201, "close", b"ok");
    assert!(cli.srv_fin);
}

#[test]
fn parsing_edges_byte_at_a_time_and_limits() {
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44010, 25.0);

    // Mixed case, duplicate Content-Length (same value, leading zeros, spaces), pipelined
    // request after body, percent-encoded literal path, preserved query.
    let pipelined = concat!(
        "POST /readings?x=%20%2F HTTP/1.1\r\n",
        "HOST: Plain.Orbe.Test\r\n",
        "content-length: 004\r\n",
        "Content-Length: 4, 004\r\n",
        "CoNnEcTiOn: Keep-Alive\r\n",
        "Content-Encoding: identity\r\n",
        "\r\n",
        "pingGET /a%20b?q=1 HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    let whole = {
        let (mut n2, mut a2) = associated_extended();
        let mut c2 = ClientStream::open(&mut n2, &mut a2, 44011, 25.0);
        c2.send(&mut n2, &mut a2, pipelined.as_bytes());
        c2.take_rx()
    };
    for &b in pipelined.as_bytes() {
        cli.send(&mut net, &mut air, &[b]);
    }
    let raw = cli.take_rx();
    assert_eq!(raw, whole, "byte-at-a-time diverged from one segment");
    let msgs = parse_msgs(raw.as_bytes()).unwrap_or_else(|e| panic!("{e}\n{raw}"));
    assert_eq!(msgs.len(), 2, "{raw}");
    assert_eq!(msgs[0].status, 201, "{raw}");
    assert_eq!(msgs[0].body, b"ok");
    assert_eq!(msgs[0].connection, "keep-alive");
    assert_eq!(msgs[1].status, 200, "{raw}");
    assert_eq!(msgs[1].body, b"encoded");
    assert_eq!(net.http_requests()[0].body, b"ping");
    assert_eq!(net.http_requests()[0].query.as_deref(), Some("x=%20%2F"));
    assert_eq!(net.http_requests()[0].host, "plain.orbe.test");
    assert_eq!(net.http_requests()[1].path, "/a%20b");
    assert!(!cli.srv_fin);

    // obs-fold -> 400 + close.
    cli.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\nX-Fold: hello\r\n world\r\n\r\n",
    );
    let fold = cli.take_rx();
    expect_one(&fold, 400, "close", b"Bad Request");
    assert!(cli.srv_fin);

    // Duplicate Content-Length with different values must not answer a pipelined GET.
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44012, 25.0);
    cli.send(
        &mut net,
        &mut air,
        concat!(
            "POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\n",
            "Content-Length: 4\r\nContent-Length: 5\r\n\r\n",
            "pingGET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        )
        .as_bytes(),
    );
    expect_one(&cli.take_rx(), 400, "close", b"Bad Request");
    assert!(cli.srv_fin);

    // Signs are illegal; OWS around decimal and leading zeros are legal.
    for (sport, req, ok) in [
        (
            44013u16,
            "POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: +4\r\n\r\nping",
            false,
        ),
        (
            44014,
            "POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: -0\r\n\r\n",
            false,
        ),
        (
            44015,
            "POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: \t4 \r\n\r\nping",
            true,
        ),
        (
            44016,
            "POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 00000000000000000004\r\n\r\nping",
            true,
        ),
    ] {
        let (mut net, mut air) = associated_extended();
        let mut cli = ClientStream::open(&mut net, &mut air, sport, 25.0);
        cli.send(&mut net, &mut air, req.as_bytes());
        let raw = cli.take_rx();
        if ok {
            let m = expect_one(&raw, 201, "keep-alive", b"ok");
            assert_eq!(m.content_length, Some(2), "{raw}");
            assert_eq!(net.http_requests()[0].body, b"ping", "{req} -> {raw}");
        } else {
            expect_one(&raw, 400, "close", b"Bad Request");
            assert!(cli.srv_fin, "{req} -> {raw}");
            assert!(net.http_requests().is_empty(), "{req}");
        }
    }

    // IPv4 literal host with and without default port; non-default port does not match.
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44018, 25.0);
    cli.send(
        &mut net,
        &mut air,
        b"GET /ip HTTP/1.1\r\nHost: 192.168.4.1\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "keep-alive", b"ip-ok");
    cli.send(
        &mut net,
        &mut air,
        b"GET /ip HTTP/1.1\r\nHost: 192.168.4.1:80\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "keep-alive", b"ip-ok");
    cli.send(
        &mut net,
        &mut air,
        b"GET /ip HTTP/1.1\r\nHost: 192.168.4.1:81\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 404, "keep-alive", b"Not Found");

    // Percent-encoded paths and empty query.
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44019, 25.0);
    cli.send(
        &mut net,
        &mut air,
        b"GET /c%6Fnfig HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 404, "keep-alive", b"Not Found");
    cli.send(
        &mut net,
        &mut air,
        b"GET /a%2Fb HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 404, "keep-alive", b"Not Found");
    cli.send(
        &mut net,
        &mut air,
        b"GET /config? HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "keep-alive", br#"{"interval_s":5}"#);

    // Over-long unterminated request line -> 400 + close.
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44020, 25.0);
    let mut huge = b"GET /".to_vec();
    huge.resize(MAX_HEADER_BYTES + 500, b'A');
    for chunk in huge.chunks(1000) {
        cli.send(&mut net, &mut air, chunk);
        if cli.srv_fin {
            break;
        }
    }
    expect_one(&cli.take_rx(), 400, "close", b"Bad Request");
    assert!(cli.srv_fin);

    // Header limit boundary: MAX_HEADER_BYTES is inclusive of the terminating `\r\n\r\n`.
    // Complete block of exactly MAX_HEADER_BYTES is accepted; +1 is 400; incomplete block of
    // exactly MAX_HEADER_BYTES without a terminator gets 400 and closes immediately.
    let prefix = b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\nX-Pad: ";
    let suffix = b"\r\n\r\n";
    let pad = MAX_HEADER_BYTES - prefix.len() - suffix.len();
    let mut exact = prefix.to_vec();
    exact.extend(std::iter::repeat_n(b'a', pad));
    exact.extend(suffix);
    assert_eq!(exact.len(), MAX_HEADER_BYTES);

    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44021, 25.0);
    for chunk in exact.chunks(1000) {
        cli.send(&mut net, &mut air, chunk);
    }
    expect_one(&cli.take_rx(), 200, "keep-alive", br#"{"interval_s":5}"#);
    assert!(!cli.srv_fin);

    let mut over = exact.clone();
    over.insert(prefix.len(), b'b');
    assert_eq!(over.len(), MAX_HEADER_BYTES + 1);
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44022, 25.0);
    for chunk in over.chunks(1000) {
        cli.send(&mut net, &mut air, chunk);
        if cli.srv_fin {
            break;
        }
    }
    expect_one(&cli.take_rx(), 400, "close", b"Bad Request");
    assert!(cli.srv_fin);

    let mut incomplete = exact[..exact.len() - 4].to_vec();
    incomplete.extend(b"aaaa");
    assert_eq!(incomplete.len(), MAX_HEADER_BYTES);
    assert!(!incomplete.windows(4).any(|w| w == b"\r\n\r\n"));
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44023, 25.0);
    for chunk in incomplete.chunks(1000) {
        cli.send(&mut net, &mut air, chunk);
    }
    expect_one(&cli.take_rx(), 400, "close", b"Bad Request");
    assert!(cli.srv_fin);
}

#[test]
fn body_limit_exact_and_one_over() {
    let prefix = format!(
        "POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: {MAX_BODY_BYTES}\r\n\r\n"
    );
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44100, 25.0);
    cli.send(&mut net, &mut air, prefix.as_bytes());
    assert!(cli.rx_bytes.is_empty(), "must not answer before the body");
    let mut left = MAX_BODY_BYTES;
    let chunk = vec![b'B'; 8000];
    while left > 1 {
        let mut n = left.min(8000);
        if n == left {
            n -= 1;
        }
        cli.send(&mut net, &mut air, &chunk[..n]);
        assert!(
            cli.rx_bytes.is_empty(),
            "answered with {} bytes still owed",
            left - n
        );
        left -= n;
    }
    assert_eq!(left, 1);
    cli.send(&mut net, &mut air, b"Z");
    expect_one(&cli.take_rx(), 201, "keep-alive", b"ok");
    assert_eq!(net.http_requests()[0].body.len(), MAX_BODY_BYTES);
    assert_eq!(*net.http_requests()[0].body.last().unwrap(), b'Z');

    for (sport, cl) in [
        (44101u16, format!("{}", MAX_BODY_BYTES + 1)),
        (44102, format!("{:0>12}", MAX_BODY_BYTES + 1)),
    ] {
        let over = format!(
            "POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: {cl}\r\n\r\n"
        );
        let (mut net, mut air) = associated_extended();
        let mut cli = ClientStream::open(&mut net, &mut air, sport, 25.0);
        cli.send(&mut net, &mut air, over.as_bytes());
        expect_one(&cli.take_rx(), 400, "close", b"Bad Request");
        assert!(cli.srv_fin);
        assert!(net.http_requests().is_empty());
    }
}

#[test]
fn response_framing_matches_what_httpclient_reads() {
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44200, 25.0);

    cli.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    let raw = cli.take_rx();
    let m = expect_one(&raw, 200, "keep-alive", br#"{"interval_s":5}"#);
    assert_eq!(m.reason, "OK");
    assert_eq!(m.content_type.as_deref(), Some("application/json"));
    let view = httpclient_view(&raw);
    assert!(
        view.contains("code=200") && view.contains("size=16") && view.contains("reuse=true"),
        "{view}"
    );

    cli.send(
        &mut net,
        &mut air,
        b"GET /empty HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    let raw = cli.take_rx();
    let m = expect_one(&raw, 200, "keep-alive", b"");
    assert_eq!(m.content_length, Some(0));
    assert!(httpclient_view(&raw).contains("size=0"));

    cli.send(
        &mut net,
        &mut air,
        b"GET /cafe HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "keep-alive", "caf\u{e9}".as_bytes());

    cli.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 1\r\n\r\nZ",
    );
    let raw = cli.take_rx();
    let m = expect_one(&raw, 201, "keep-alive", b"ok");
    assert_eq!(m.reason, "Created");
    assert_eq!(m.content_type.as_deref(), Some("text/plain; charset=utf-8"));
    let view = httpclient_view(&raw);
    assert!(
        view.contains("code=201") && view.contains("size=2"),
        "{view}"
    );

    cli.send(
        &mut net,
        &mut air,
        b"HEAD /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    let raw = cli.take_rx();
    assert!(raw.starts_with("HTTP/1.1 200 OK\r\n"), "{raw}");
    assert!(raw.contains("Content-Length: 10\r\n"), "{raw}");
    assert!(raw.contains("Connection: keep-alive\r\n"), "{raw}");
    assert!(
        raw.ends_with("\r\n\r\n"),
        "HEAD must not send a body: {raw:?}"
    );
    let view = httpclient_view(&raw);
    assert!(
        view.contains("code=200") && view.contains("size=10"),
        "{view}"
    );

    // Next request on the same connection still frames cleanly after HEAD.
    cli.send(
        &mut net,
        &mut air,
        b"GET /missing HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    let raw = cli.take_rx();
    let m = expect_one(&raw, 404, "keep-alive", b"Not Found");
    assert_eq!(m.reason, "Not Found");
    let view = httpclient_view(&raw);
    assert!(
        view.contains("code=404") && view.contains("size=9") && view.contains("reuse=true"),
        "{view}"
    );

    cli.send(
        &mut net,
        &mut air,
        b"PUT /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    let m = expect_one(&cli.take_rx(), 405, "keep-alive", b"Method Not Allowed");
    assert_eq!(m.allow.as_deref(), Some("GET, HEAD"));

    cli.send(
        &mut net,
        &mut air,
        b"GET /readings HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    let m = expect_one(&cli.take_rx(), 405, "keep-alive", b"Method Not Allowed");
    assert_eq!(m.allow.as_deref(), Some("POST, PUT, PATCH, DELETE"));

    // 400 and 501 close; HTTPClient sees reuse=false and no Transfer-Encoding.
    cli.send(&mut net, &mut air, b"GET /config HTTP/1.1\r\n\r\n");
    let raw = cli.take_rx();
    expect_one(&raw, 400, "close", b"Bad Request");
    assert!(cli.srv_fin);
    let view = httpclient_view(&raw);
    assert!(
        view.contains("code=400") && view.contains("size=11") && view.contains("reuse=false"),
        "{view}"
    );

    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44201, 25.0);
    cli.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
    );
    let raw = cli.take_rx();
    expect_one(&raw, 501, "close", b"Not Implemented");
    assert!(cli.srv_fin);
    assert!(!raw.to_ascii_lowercase().contains("transfer-encoding"));

    // 204 omits Content-Length and keeps the connection reusable.
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44202, 25.0);
    cli.send(
        &mut net,
        &mut air,
        b"PUT /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 0\r\n\r\n",
    );
    let raw = cli.take_rx();
    assert!(raw.starts_with("HTTP/1.1 204 "), "{raw}");
    assert!(
        !raw.to_ascii_lowercase().contains("content-length"),
        "{raw}"
    );
    assert!(raw.contains("Connection: keep-alive\r\n"), "{raw}");
    assert!(raw.ends_with("\r\n\r\n"), "{raw:?}");
    cli.send(
        &mut net,
        &mut air,
        b"GET /empty HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "keep-alive", b"");
}

#[test]
fn keep_alive_pipeline_fin_and_zero_window_close() {
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 44300, 25.0);

    // Pipelined: good, then malformed, then another good that must not be answered.
    cli.send(
        &mut net,
        &mut air,
        concat!(
            "GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
            "GET /config HTTP/1.1\r\n\r\n",
            "GET /empty HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        )
        .as_bytes(),
    );
    let raw = cli.take_rx();
    let msgs = parse_msgs(raw.as_bytes()).unwrap_or_else(|e| panic!("{e}\n{raw}"));
    assert_eq!(
        msgs.len(),
        2,
        "malformed pipeline must stop after 400\n{raw}"
    );
    assert_eq!(msgs[0].status, 200);
    assert_eq!(msgs[1].status, 400);
    assert_eq!(msgs[1].connection, "close");
    assert!(cli.srv_fin);
    assert_eq!(
        net.http_requests()
            .iter()
            .map(|r| r.status)
            .collect::<Vec<_>>(),
        vec![200]
    );

    // FIN carried with a complete keep-alive request answers 200 then FINs (no 400).
    let mut cli = ClientStream::open(&mut net, &mut air, 44301, cli.t_ms + 5.0);
    cli.send_fin_with(
        &mut net,
        &mut air,
        b"GET /empty HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "keep-alive", b"");
    assert!(cli.srv_fin);

    // Connection: close while peer window is 0 -> persist probe, then full response + FIN.
    let mut cli = ClientStream::open(&mut net, &mut air, 44304, cli.t_ms + 5.0);
    cli.send(&mut net, &mut air, b"GET /config HTTP/1.1\r\n");
    assert!(cli.rx_bytes.is_empty());
    cli.wnd = 0;
    cli.send(
        &mut net,
        &mut air,
        b"Host: plain.orbe.test\r\nConnection: close\r\n\r\n",
    );
    assert!(cli.rx_bytes.is_empty());
    assert!(!cli.srv_fin);
    let before = sent_tcp(&air).len();
    cli.advance(&mut net, &mut air, 700.0);
    assert!(cli.rx_bytes.is_empty());
    let probe = sent_tcp(&air)[before..].iter().any(|s| {
        s.dport == cli.sport
            && s.payload.is_empty()
            && s.seq == cli.srv_seq.wrapping_sub(1)
            && s.flags & TCP_ACK != 0
    });
    assert!(probe, "expected a zero-window persist probe");
    cli.wnd = 5760;
    cli.send_flags(&mut net, &mut air, TCP_ACK, &[]);
    expect_one(&cli.take_rx(), 200, "close", br#"{"interval_s":5}"#);
    assert!(cli.srv_fin);

    // Small window with Connection: close delivers every byte then FIN.
    let mut cli = ClientStream::open(&mut net, &mut air, 44305, cli.t_ms + 5.0);
    cli.wnd = 40;
    cli.ack_wnd = 40;
    cli.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\nConnection: close\r\n\r\n",
    );
    expect_one(&cli.take_rx(), 200, "close", br#"{"interval_s":5}"#);
    assert!(cli.srv_fin);
}

#[test]
fn request_and_keepalive_timeouts_reclaim_slots_and_answer_408() {
    assert_eq!(REQUEST_TIMEOUT_PS, 60_000_000_000_000);
    assert_eq!(KEEPALIVE_TIMEOUT_PS, 75_000_000_000_000);

    // 1. 16 active keep-alive connections fill the table; 17th SYN gets RST; closing frees them.
    let (mut net, mut air) = associated_extended();
    let mut t = 25.0;
    let mut clients = Vec::new();
    for i in 0..16u16 {
        let mut cli = ClientStream::open(&mut net, &mut air, 45000 + i, t);
        cli.send(
            &mut net,
            &mut air,
            b"GET /empty HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        );
        expect_one(&cli.take_rx(), 200, "keep-alive", b"");
        t = cli.t_ms + 1.0;
        clients.push(cli);
    }
    let seen = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(t),
        sta_tcp(
            46000,
            HTTP_PORT,
            0x1111_0001,
            0,
            TCP_SYN,
            5760,
            Some(1436),
            &[],
        ),
    );
    run_step(&mut net, &mut air, ms(t + 5.0));
    let segs = sent_tcp(&air);
    let rst = segs[seen..].iter().find(|s| s.dport == 46000);
    assert!(rst.is_some_and(|s| s.flags & TCP_RST != 0));

    let mut now = t + 10.0;
    for cli in &mut clients {
        cli.t_ms = now;
        cli.send_fin(&mut net, &mut air);
        assert!(cli.srv_fin);
        now = cli.t_ms + 2.0;
    }

    // 2. 16 stalled partial-header connections fill the table; 17th gets RST before 60 s.
    //    After 60 s every stalled connection gets 408 Request Timeout + Connection: close + FIN.
    //    Once clients close on FIN, a 17th connection opens and succeeds immediately.
    let mut held = Vec::new();
    t = now + 5.0;
    for i in 0..16u16 {
        let mut cli = ClientStream::open(&mut net, &mut air, 47000 + i, t);
        cli.send(&mut net, &mut air, b"GET /config HTTP/1.1\r\nHo");
        assert!(cli.rx_bytes.is_empty());
        t = cli.t_ms + 1.0;
        held.push(cli);
    }
    let seen = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(t),
        sta_tcp(
            46001,
            HTTP_PORT,
            0x2222_0002,
            0,
            TCP_SYN,
            5760,
            Some(1436),
            &[],
        ),
    );
    run_step(&mut net, &mut air, ms(t + 3.0));
    let segs = sent_tcp(&air);
    let rst = segs[seen..].iter().find(|s| s.dport == 46001);
    assert!(rst.is_some_and(|s| s.flags & TCP_RST != 0));

    let wait_until = t + 61_000.0;
    run_step(&mut net, &mut air, ms(wait_until));
    let mut close_at = wait_until;
    for cli in &mut held {
        cli.t_ms = close_at;
        cli.collect(&mut net, &mut air);
        expect_one(&cli.take_rx(), 408, "close", b"Request Timeout");
        assert!(cli.srv_fin);
        cli.send_fin(&mut net, &mut air);
        close_at = cli.t_ms + 2.0;
    }
    let mut fresh = ClientStream::open(&mut net, &mut air, 46002, close_at + 5.0);
    fresh.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&fresh.take_rx(), 200, "keep-alive", br#"{"interval_s":5}"#);

    // 3. Even 16 completely vanished peers that never ACK the 408+FIN free their slots after
    //    the 60 s HTTP request timeout plus TCP retransmission abort (~19.5 s).
    let (mut net, mut air) = associated_extended();
    let mut t = 25.0;
    for i in 0..16u16 {
        let mut cli = ClientStream::open(&mut net, &mut air, 47100 + i, t);
        cli.send(&mut net, &mut air, b"GET /config HTTP/1.1\r\nHo");
        t = cli.t_ms + 1.0;
    }
    let after_abort = t + 82_000.0;
    run_step(&mut net, &mut air, ms(after_abort));
    let mut fresh = ClientStream::open(&mut net, &mut air, 47200, after_abort + 5.0);
    fresh.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&fresh.take_rx(), 200, "keep-alive", br#"{"interval_s":5}"#);

    // 4. Silent connection after accept gets 408 at 60 s (not before).
    let (mut net, mut air) = associated_extended();
    let mut silent = ClientStream::open(&mut net, &mut air, 47300, 25.0);
    silent.advance(&mut net, &mut air, 59_000.0);
    assert!(silent.rx_bytes.is_empty() && !silent.srv_fin);
    silent.advance(&mut net, &mut air, 1_500.0);
    expect_one(&silent.take_rx(), 408, "close", b"Request Timeout");
    assert!(silent.srv_fin);

    // 5. Partial body resets the 60 s request timer on each received byte, then sends 408.
    let (mut net, mut air) = associated_extended();
    let mut slow = ClientStream::open(&mut net, &mut air, 47301, 25.0);
    slow.send(
        &mut net,
        &mut air,
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 10\r\n\r\n1234",
    );
    slow.advance(&mut net, &mut air, 40_000.0);
    assert!(slow.rx_bytes.is_empty() && !slow.srv_fin);
    slow.send(&mut net, &mut air, b"567");
    slow.advance(&mut net, &mut air, 30_000.0);
    assert!(
        slow.rx_bytes.is_empty() && !slow.srv_fin,
        "timer must reset on each received body chunk"
    );
    slow.advance(&mut net, &mut air, 31_000.0);
    expect_one(&slow.take_rx(), 408, "close", b"Request Timeout");
    assert!(slow.srv_fin);

    // 6. Idle keep-alive connection stays open past 60 s and closes cleanly without 408 at 75 s.
    let (mut net, mut air) = associated_extended();
    let mut idle = ClientStream::open(&mut net, &mut air, 47302, 25.0);
    idle.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&idle.take_rx(), 200, "keep-alive", br#"{"interval_s":5}"#);
    idle.advance(&mut net, &mut air, 65_000.0);
    assert!(
        idle.rx_bytes.is_empty() && !idle.srv_fin,
        "idle keep-alive must not trip the 60 s request timeout: {}",
        idle.text()
    );
    idle.advance(&mut net, &mut air, 11_000.0);
    assert!(
        idle.rx_bytes.is_empty(),
        "keep-alive idle timeout must not send 408, got {:?}",
        idle.text()
    );
    assert!(idle.srv_fin, "keep-alive idle timeout must close with FIN");
}

#[test]
fn adversarial_exchange_is_deterministic_across_splits_and_rewind() {
    let probe = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(11.0), common::assoc(common::SSID, None))
        .send(
            ms(25.0),
            sta_tcp(
                49000,
                HTTP_PORT,
                0x1111_0000,
                0,
                TCP_SYN,
                5760,
                Some(1436),
                &[],
            ),
        );
    let mut air = Air::new(probe);
    let mut net = Network::new(extended_http_config());
    air.run_through(&mut net, ms(30.0));
    let synack = sent_tcp(&air)
        .into_iter()
        .find(|s| s.flags & TCP_SYN != 0 && s.flags & TCP_ACK != 0)
        .expect("SYN+ACK");
    let srv = synack.seq.wrapping_add(1);
    let mut cli = 0x1111_0001u32;

    let r_get = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 16\r\nConnection: keep-alive\r\n\r\n{\"interval_s\":5}";
    let r_post = b"HTTP/1.1 201 Created\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok";
    let r_empty = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 0\r\nConnection: keep-alive\r\n\r\n";
    let r_400 = b"HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 11\r\nConnection: close\r\n\r\nBad Request";

    let mut push = |script: Script, t: f64, flags: u8, payload: &[u8], ack: u32| -> Script {
        let seg = sta_tcp(49000, HTTP_PORT, cli, ack, flags, 5760, None, payload);
        cli = cli
            .wrapping_add(payload.len() as u32)
            .wrapping_add(u32::from(flags & TCP_FIN != 0));
        script.send(ms(t), seg)
    };

    let mut script = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(11.0), common::assoc(common::SSID, None))
        .send(
            ms(25.0),
            sta_tcp(
                49000,
                HTTP_PORT,
                0x1111_0000,
                0,
                TCP_SYN,
                5760,
                Some(1436),
                &[],
            ),
        );
    script = push(script, 29.0, TCP_ACK, &[], srv);
    script = push(
        script,
        35.0,
        TCP_PSH | TCP_ACK,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        srv,
    );
    let ack1 = srv.wrapping_add(r_get.len() as u32);
    script = push(
        script,
        50.0,
        TCP_PSH | TCP_ACK,
        b"POST /readings HTTP/1.1\r\nHost: plain.orbe.test\r\nContent-Length: 5\r\n\r\n",
        ack1,
    );
    let mut body = b"hello".to_vec();
    body.extend(b"GET /empty HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n");
    script = push(script, 60.0, TCP_PSH | TCP_ACK, &body, ack1);
    let ack2 = ack1.wrapping_add((r_post.len() + r_empty.len()) as u32);
    script = push(
        script,
        80.0,
        TCP_PSH | TCP_ACK,
        b"GET /config HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n",
        ack2,
    );
    let ack3 = ack2.wrapping_add(r_400.len() as u32).wrapping_add(1);
    script = push(script, 95.0, TCP_ACK, &[], ack3);
    let until = ms(110.0);

    let mut want_air = Air::new(script.clone());
    let mut want_net = Network::new(extended_http_config());
    want_air.run_through(&mut want_net, until);
    let statuses: Vec<u16> = want_net.http_requests().iter().map(|r| r.status).collect();
    assert_eq!(statuses, vec![200, 201, 200]);

    for seed in 1..=8u64 {
        let mut air = Air::new(script.clone());
        let mut net = Network::new(extended_http_config());
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        air.run(&mut net, until, &mut |from, to| {
            random_limit(&mut rng, from, to)
        });
        assert_eq!(air.seen, want_air.seen, "split seed {seed}");
        assert_eq!(net, want_net, "split seed {seed}");
    }

    for cut_ms in [12.0, 27.0, 36.0, 52.0, 61.0, 81.0, 96.0] {
        let cut = ms(cut_ms);
        let mut air = Air::new(script.clone());
        let mut net = Network::new(extended_http_config());
        air.run_through(&mut net, cut);
        let ckpt_air = air.clone();
        let ckpt_net = net.clone();
        air.run_through(&mut net, until);
        assert_eq!(air.seen, want_air.seen, "original past {cut_ms}");
        assert_eq!(net, want_net, "original past {cut_ms}");
        let mut re_air = ckpt_air;
        let mut re_net = ckpt_net;
        re_air.run_through(&mut re_net, until);
        assert_eq!(re_air.seen, want_air.seen, "rewind from {cut_ms}");
        assert_eq!(re_net, want_net, "rewind from {cut_ms}");
    }
}

#[test]
fn timeout_408_and_keepalive_idle_are_deterministic_across_splits_and_rewind() {
    // Three concurrent connections:
    //  - 49100: accepted at 30 ms, never sends a byte -> 408 + FIN at 60_030 ms.
    //  - 49101: accepted at 40 ms, sends partial headers at 42 ms and 2_000 ms -> 408 + FIN at 60_040 ms.
    //  - 49102: completes GET /config at 50 ms -> idle keep-alive FIN without 408 at 75_050 ms.
    let probe = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(11.0), common::assoc(common::SSID, None))
        .send(
            ms(25.0),
            sta_tcp(49100, HTTP_PORT, 0x1000, 0, TCP_SYN, 5760, Some(1436), &[]),
        )
        .send(
            ms(35.0),
            sta_tcp(49101, HTTP_PORT, 0x2000, 0, TCP_SYN, 5760, Some(1436), &[]),
        )
        .send(
            ms(45.0),
            sta_tcp(49102, HTTP_PORT, 0x3000, 0, TCP_SYN, 5760, Some(1436), &[]),
        );
    let mut probe_air = Air::new(probe);
    let mut probe_net = Network::new(extended_http_config());
    probe_air.run_through(&mut probe_net, ms(50.0));
    let synacks = sent_tcp(&probe_air);
    let srv_of = |port: u16| {
        synacks
            .iter()
            .find(|s| s.dport == port && s.flags == TCP_SYN | TCP_ACK)
            .expect("SYN+ACK")
            .seq
            .wrapping_add(1)
    };
    let (srv0, srv1, srv2) = (srv_of(49100), srv_of(49101), srv_of(49102));
    let r_get_len = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 16\r\nConnection: keep-alive\r\n\r\n{\"interval_s\":5}".len() as u32;

    let script = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(11.0), common::assoc(common::SSID, None))
        // Conn 0: silent after accept at 30 ms.
        .send(
            ms(25.0),
            sta_tcp(49100, HTTP_PORT, 0x1000, 0, TCP_SYN, 5760, Some(1436), &[]),
        )
        .send(
            ms(30.0),
            sta_tcp(49100, HTTP_PORT, 0x1001, srv0, TCP_ACK, 5760, None, &[]),
        )
        // Conn 1: partial headers at 42 ms, reset at 2_000 ms.
        .send(
            ms(35.0),
            sta_tcp(49101, HTTP_PORT, 0x2000, 0, TCP_SYN, 5760, Some(1436), &[]),
        )
        .send(
            ms(40.0),
            sta_tcp(49101, HTTP_PORT, 0x2001, srv1, TCP_ACK, 5760, None, &[]),
        )
        .send(
            ms(42.0),
            sta_tcp(
                49101,
                HTTP_PORT,
                0x2001,
                srv1,
                TCP_PSH | TCP_ACK,
                5760,
                None,
                b"GET /config ",
            ),
        )
        // Conn 2: complete keep-alive GET at 50 ms, ACK response at 60 ms, then idle.
        .send(
            ms(45.0),
            sta_tcp(49102, HTTP_PORT, 0x3000, 0, TCP_SYN, 5760, Some(1436), &[]),
        )
        .send(
            ms(48.0),
            sta_tcp(49102, HTTP_PORT, 0x3001, srv2, TCP_ACK, 5760, None, &[]),
        )
        .send(
            ms(50.0),
            sta_tcp(
                49102,
                HTTP_PORT,
                0x3001,
                srv2,
                TCP_PSH | TCP_ACK,
                5760,
                None,
                b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
            ),
        )
        .send(
            ms(60.0),
            sta_tcp(
                49102,
                HTTP_PORT,
                0x3001 + 47,
                srv2.wrapping_add(r_get_len),
                TCP_ACK,
                5760,
                None,
                &[],
            ),
        )
        // Conn 1 sends another partial header fragment at 2_000 ms, which must not move its 60_040 ms deadline.
        .send(
            ms(2_000.0),
            sta_tcp(
                49101,
                HTTP_PORT,
                0x2001 + 12,
                srv1,
                TCP_PSH | TCP_ACK,
                5760,
                None,
                b"HTTP/1.1\r\nHo",
            ),
        );

    let until = ms(76_000.0);
    let mut want_air = Air::new(script.clone());
    let mut want_net = Network::new(extended_http_config());
    want_air.run_through(&mut want_net, until);

    // Verify all three deadlines fired as expected.
    let segs = sent_tcp(&want_air);
    for port in [49100u16, 49101] {
        assert!(
            segs.iter().any(|s| s.dport == port
                && s.flags & TCP_FIN != 0
                && s.payload.starts_with(b"HTTP/1.1 408 Request Timeout\r\n")),
            "port {port} missing 408+FIN"
        );
    }
    assert!(
        segs.iter()
            .any(|s| s.dport == 49102 && s.flags & TCP_FIN != 0 && s.payload.is_empty()),
        "port 49102 missing clean idle keep-alive FIN"
    );
    assert!(
        !segs
            .iter()
            .any(|s| s.dport == 49102 && s.payload.starts_with(b"HTTP/1.1 408")),
        "port 49102 must not get 408 on idle keep-alive"
    );

    // Random split schedules match byte for byte.
    for seed in 1..=8u64 {
        let mut air = Air::new(script.clone());
        let mut net = Network::new(extended_http_config());
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        air.run(&mut net, until, &mut |from, to| {
            random_limit(&mut rng, from, to)
        });
        assert_eq!(air.seen, want_air.seen, "timeout split seed {seed}");
        assert_eq!(net, want_net, "timeout split seed {seed}");
    }

    // Clone + rewind checkpoints before, between, and right around the 60 s and 75 s deadlines.
    for cut_ms in [100.0, 2_001.0, 60_029.0, 60_035.0, 60_039.0, 75_049.0] {
        let cut = ms(cut_ms);
        let mut air = Air::new(script.clone());
        let mut net = Network::new(extended_http_config());
        air.run_through(&mut net, cut);
        let ckpt_air = air.clone();
        let ckpt_net = net.clone();

        air.run_through(&mut net, until);
        assert_eq!(air.seen, want_air.seen, "original past {cut_ms} ms");
        assert_eq!(net, want_net, "original past {cut_ms} ms");

        let mut re_air = ckpt_air;
        let mut re_net = ckpt_net;
        re_air.run_through(&mut re_net, until);
        assert_eq!(re_air.seen, want_air.seen, "rewind from {cut_ms} ms");
        assert_eq!(re_net, want_net, "rewind from {cut_ms} ms");
        assert_eq!(re_net.http_requests(), want_net.http_requests());
    }
}

#[test]
fn slow_drip_header_times_out_at_60s_and_fin_wait_2_reclaims_slots() {
    // Slow-dripping header bytes must not restart the 60 s header deadline.
    let (mut net, mut air) = associated_extended();
    let mut cli = ClientStream::open(&mut net, &mut air, 50001, 25.0);
    cli.send(&mut net, &mut air, b"GET /config HTTP/1.1\r\nX-Drip: ");
    cli.advance(&mut net, &mut air, 59_000.0);
    assert!(cli.rx_bytes.is_empty() && !cli.srv_fin);
    cli.send(&mut net, &mut air, b"a");
    cli.advance(&mut net, &mut air, 2_000.0);
    expect_one(&cli.take_rx(), 408, "close", b"Request Timeout");
    assert!(cli.srv_fin);

    // Same rule on a second request over a reused keep-alive connection.
    let mut ka = ClientStream::open(&mut net, &mut air, 50002, cli.t_ms + 5.0);
    ka.send(
        &mut net,
        &mut air,
        b"GET /empty HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&ka.take_rx(), 200, "keep-alive", b"");
    ka.advance(&mut net, &mut air, 20_000.0);
    ka.send(&mut net, &mut air, b"GET /config HTTP/1.1\r\nX-Drip: ");
    ka.advance(&mut net, &mut air, 30_000.0);
    ka.send(&mut net, &mut air, b"b");
    ka.advance(&mut net, &mut air, 29_000.0);
    assert!(ka.rx_bytes.is_empty() && !ka.srv_fin);
    ka.advance(&mut net, &mut air, 2_000.0);
    expect_one(&ka.take_rx(), 408, "close", b"Request Timeout");
    assert!(ka.srv_fin);

    // 16 stalled connections get 408+FIN; clients ACK without sending FIN (FIN-WAIT-2).
    // TCP's 60 s FIN-WAIT-2 timeout reclaims the slots so a 17th connection succeeds.
    let (mut net, mut air) = associated_extended();
    let mut t = 25.0;
    let mut held = Vec::new();
    for i in 0..16u16 {
        let mut c = ClientStream::open(&mut net, &mut air, 51000 + i, t);
        c.send(&mut net, &mut air, b"GET /config HTTP/1.1\r\nHo");
        t = c.t_ms + 1.0;
        held.push(c);
    }
    let mut now = t + 61_000.0;
    run_step(&mut net, &mut air, ms(now));
    for c in &mut held {
        c.t_ms = now;
        c.collect(&mut net, &mut air);
        expect_one(&c.take_rx(), 408, "close", b"Request Timeout");
        assert!(c.srv_fin);
        now = c.t_ms + 1.0;
    }
    // Before 60 s in FIN-WAIT-2, slots are still occupied.
    let before_exp = now + 50_000.0;
    let seen = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(before_exp),
        sta_tcp(
            52000,
            HTTP_PORT,
            0x7777_0000,
            0,
            TCP_SYN,
            5760,
            Some(1436),
            &[],
        ),
    );
    run_step(&mut net, &mut air, ms(before_exp + 5.0));
    let rst = sent_tcp(&air)[seen..]
        .iter()
        .find(|s| s.dport == 52000)
        .cloned();
    assert!(rst.is_some_and(|s| s.flags & TCP_RST != 0));

    // After 60 s in FIN-WAIT-2, slots are silently reclaimed and a 17th client gets 200 OK.
    let after_exp = now + 62_000.0;
    run_step(&mut net, &mut air, ms(after_exp));
    let mut fresh = ClientStream::open(&mut net, &mut air, 52001, after_exp + 5.0);
    fresh.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&fresh.take_rx(), 200, "keep-alive", br#"{"interval_s":5}"#);

    // Same for 16 keep-alive connections that idle out at 75 s with FIN and never receive client FIN.
    let (mut net, mut air) = associated_extended();
    let mut t = 25.0;
    let mut cl = Vec::new();
    for i in 0..16u16 {
        let mut c = ClientStream::open(&mut net, &mut air, 59100 + i, t);
        c.send(
            &mut net,
            &mut air,
            b"GET /empty HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        );
        expect_one(&c.take_rx(), 200, "keep-alive", b"");
        t = c.t_ms + 1.0;
        cl.push(c);
    }
    let mut now = t + 76_000.0;
    run_step(&mut net, &mut air, ms(now));
    for c in &mut cl {
        c.t_ms = now;
        c.collect(&mut net, &mut air);
        assert!(c.srv_fin && c.rx_bytes.is_empty());
        now = c.t_ms + 1.0;
    }
    let after_fw2 = now + 62_000.0;
    run_step(&mut net, &mut air, ms(after_fw2));
    let mut fresh = ClientStream::open(&mut net, &mut air, 59200, after_fw2 + 5.0);
    fresh.send(
        &mut net,
        &mut air,
        b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
    );
    expect_one(&fresh.take_rx(), 200, "keep-alive", br#"{"interval_s":5}"#);
}
