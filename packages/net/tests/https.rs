//! HTTPS on the router's port 443 over the 802.11 air, with rustls as the station's TLS client:
//! the handshake and requests through server TCP, the `http` rows with scheme `https`, a
//! client's alert as a `tls_alert` row, `close_notify` each way and a TCP close without it, the
//! handshake timeout, the server's burst inside the in-flight cap, ties with plain HTTP's
//! deadlines, and a `Clone` taken at any step replaying the same air. rustls is a dev-dependency
//! on Linux only, so these run there.

#![cfg(target_os = "linux")]

mod common;

use std::io::Write as _;
use std::sync::Arc;

use common::lan::{self, LEASE, ROUTER, TCP_ACK, TCP_FIN, TCP_PSH, TCP_RST, TCP_SYN, TcpSegment};
use common::{Air, BSSID, STA, Script, Seen, clear, data_sent, ms};
use orbe_model::Time;
use orbe_net::tls::{TEST_CA_DER, leaf_cert_der};
use orbe_net::{
    AlertLevel, By, Config, Event, HANDSHAKE_TIMEOUT_PS, HTTP_PORT, HTTPS_PORT, HttpHost,
    HttpMethod, HttpRoute, HttpScheme, KEEPALIVE_TIMEOUT_PS, Network, Security,
};
use rustls::pki_types::{CertificateDer, ServerName};

const MSS: usize = 1436;

fn config() -> Config {
    Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_http_host(HttpHost::new("plain.orbe.test").route(
            HttpMethod::Get,
            "/config",
            HttpRoute::ok_json(r#"{"interval_s":5}"#),
        ))
        .unwrap()
        .with_http_host(
            HttpHost::tls("api.orbe.test")
                .route(HttpMethod::Post, "/readings", HttpRoute::text(201, "ok"))
                .route(HttpMethod::Get, "/big", HttpRoute::ok("b".repeat(20_000))),
        )
        .unwrap()
}

/// One thing the station's side did, so a run can be replayed.
#[derive(Clone, Debug)]
enum Step {
    Run(Time),
    Deliver(Time, Vec<u8>),
}

#[derive(Clone)]
struct Bench {
    net: Network,
    air: Air,
    log: Vec<Step>,
}

impl Bench {
    /// A network no station has joined.
    fn empty(config: Config) -> Bench {
        Bench {
            net: Network::new(config),
            air: Air::new(Script::default()),
            log: Vec::new(),
        }
    }

    /// A network the station has joined.
    fn new(config: Config) -> Bench {
        let mut b = Bench::empty(config);
        b.deliver(ms(10.0), common::auth(0, 1));
        b.deliver(ms(11.0), common::assoc(common::SSID, None));
        b.run(ms(20.0));
        b
    }

    fn step(&mut self, step: &Step) {
        match step {
            Step::Run(until) => self.run(*until),
            Step::Deliver(at, mpdu) => self.deliver(*at, mpdu.clone()),
        }
    }

    fn run(&mut self, until: Time) {
        self.log.push(Step::Run(until));
        let (net, air) = (&mut self.net, &mut self.air);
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

    fn deliver(&mut self, at: Time, mpdu: Vec<u8>) {
        self.run(at);
        self.log.push(Step::Deliver(at, mpdu.clone()));
        let frame = common::from_station(at, &mpdu);
        let ack = self.net.hear(at, &frame, common::SIGNAL);
        self.net
            .take_rows(|r| self.air.seen.push(Seen::Row(r.json())));
        self.air.seen.push(Seen::Heard(at, ack));
    }

    fn sent_tcp(&self) -> Vec<TcpSegment> {
        data_sent(&self.air)
            .into_iter()
            .filter_map(|f| {
                let msdu = &f.mpdu[24..];
                (msdu.len() >= 28 && msdu[6..8] == [0x08, 0x00] && msdu[8 + 9] == 6)
                    .then(|| lan::read_tcp(msdu))
            })
            .collect()
    }

    fn rows(&self) -> Vec<String> {
        self.air
            .rows_seen()
            .into_iter()
            .map(str::to_string)
            .collect()
    }
}

/// One client TCP stream to `dport`, which ACKs what it gets unless told not to.
struct Conn {
    sport: u16,
    dport: u16,
    cli_seq: u32,
    srv_seq: u32,
    t_ms: u64,
    seen_segs: usize,
    rx: Vec<u8>,
    srv_fin: bool,
    srv_rst: bool,
    ack: bool,
}

impl Conn {
    fn open(b: &mut Bench, sport: u16, dport: u16, start_ms: u64) -> Conn {
        let isn = 0x3000_0000u32.wrapping_add(u32::from(sport) * 13);
        let before = b.sent_tcp().len();
        b.deliver(
            ms(start_ms as f64),
            seg(sport, dport, isn, 0, TCP_SYN, Some(1436), &[]),
        );
        b.run(ms((start_ms + 3) as f64));
        let all = b.sent_tcp();
        let sa = all[before..]
            .iter()
            .find(|s| s.dport == sport)
            .expect("SYN+ACK");
        assert_eq!(sa.flags, TCP_SYN | TCP_ACK);
        let srv_seq = sa.seq.wrapping_add(1);
        let cli_seq = isn.wrapping_add(1);
        b.deliver(
            ms((start_ms + 4) as f64),
            seg(sport, dport, cli_seq, srv_seq, TCP_ACK, None, &[]),
        );
        b.run(ms((start_ms + 5) as f64));
        Conn {
            sport,
            dport,
            cli_seq,
            srv_seq,
            t_ms: start_ms + 6,
            seen_segs: b.sent_tcp().len(),
            rx: Vec::new(),
            srv_fin: false,
            srv_rst: false,
            ack: true,
        }
    }

    fn send(&mut self, b: &mut Bench, payload: &[u8]) {
        self.send_flags(b, TCP_PSH | TCP_ACK, payload);
    }

    fn send_flags(&mut self, b: &mut Bench, flags: u8, payload: &[u8]) {
        let t = self.t_ms;
        self.t_ms += 4;
        b.deliver(
            ms(t as f64),
            seg(
                self.sport,
                self.dport,
                self.cli_seq,
                self.srv_seq,
                flags,
                None,
                payload,
            ),
        );
        self.cli_seq = self
            .cli_seq
            .wrapping_add(payload.len() as u32)
            .wrapping_add(u32::from(flags & TCP_FIN != 0));
        b.run(ms((t + 3) as f64));
        self.collect(b);
    }

    fn advance(&mut self, b: &mut Bench, by_ms: u64) {
        self.t_ms += by_ms;
        b.run(ms(self.t_ms as f64));
        self.collect(b);
    }

    /// Takes the server's in-order segments, and ACKs them.
    fn collect(&mut self, b: &mut Bench) {
        let all = b.sent_tcp();
        let mut need_ack = false;
        for s in &all[self.seen_segs..] {
            if s.dport != self.sport {
                continue;
            }
            if s.flags & TCP_RST != 0 {
                self.srv_rst = true;
            }
            if s.seq == self.srv_seq {
                if !s.payload.is_empty() {
                    self.rx.extend(&s.payload);
                    self.srv_seq = self.srv_seq.wrapping_add(s.payload.len() as u32);
                    need_ack = true;
                }
                if s.flags & TCP_FIN != 0 {
                    self.srv_seq = self.srv_seq.wrapping_add(1);
                    self.srv_fin = true;
                    need_ack = true;
                }
            }
        }
        self.seen_segs = all.len();
        if need_ack && self.ack && !self.srv_rst {
            let t = self.t_ms;
            self.t_ms += 2;
            b.deliver(
                ms(t as f64),
                seg(
                    self.sport,
                    self.dport,
                    self.cli_seq,
                    self.srv_seq,
                    TCP_ACK,
                    None,
                    &[],
                ),
            );
            b.run(ms((t + 1) as f64));
            if b.sent_tcp().len() > self.seen_segs {
                self.collect(b);
            }
        }
    }
}

fn seg(
    sport: u16,
    dport: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    mss: Option<u16>,
    payload: &[u8],
) -> Vec<u8> {
    clear(
        STA,
        BSSID,
        &lan::tcp(
            LEASE, sport, ROUTER, dport, seq, ack, flags, 5760, mss, payload,
        ),
    )
}

fn rustls_client(host: &str, root: &[u8]) -> rustls::ClientConnection {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(root.to_vec())).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS12])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = ServerName::try_from(host.to_string()).unwrap();
    rustls::ClientConnection::new(Arc::new(config), name).unwrap()
}

/// Moves the client's bytes onto the stream, an MSS at a time, and the server's back, until
/// neither has more. A client error is returned once its alert has gone.
fn pump(
    b: &mut Bench,
    c: &mut Conn,
    tls: &mut rustls::ClientConnection,
) -> Result<(), rustls::Error> {
    loop {
        let mut wire = Vec::new();
        while tls.wants_write() {
            tls.write_tls(&mut wire).unwrap();
        }
        for chunk in wire.chunks(MSS) {
            c.send(b, chunk);
        }
        if wire.is_empty() {
            c.advance(b, 5);
        }
        let rx = std::mem::take(&mut c.rx);
        if rx.is_empty() && wire.is_empty() {
            return Ok(());
        }
        let mut rd = &rx[..];
        while !rd.is_empty() {
            tls.read_tls(&mut rd).unwrap();
            if let Err(e) = tls.process_new_packets() {
                let mut wire = Vec::new();
                while tls.wants_write() {
                    tls.write_tls(&mut wire).unwrap();
                }
                for chunk in wire.chunks(MSS) {
                    c.send(b, chunk);
                }
                c.advance(b, 5);
                return Err(e);
            }
        }
    }
}

fn read_all(tls: &mut rustls::ClientConnection) -> String {
    use std::io::Read;
    let mut got = Vec::new();
    let _ = tls.reader().read_to_end(&mut got);
    String::from_utf8(got).unwrap()
}

/// The station's HTTPS run: a POST and a large GET on one connection, then close_notify and
/// FIN. Returns the bench, which logged every step.
fn https_run() -> Bench {
    let mut b = Bench::new(config());
    let mut c = Conn::open(&mut b, 50_000, HTTPS_PORT, 30);
    let mut tls = rustls_client("api.orbe.test", TEST_CA_DER);
    let flight_start = b.sent_tcp().len();
    pump(&mut b, &mut c, &mut tls).unwrap();
    assert!(!tls.is_handshaking());
    // The server's first flight fits in at most four segments of one MSS.
    let flight: Vec<_> = b.sent_tcp()[flight_start..]
        .iter()
        .filter(|s| s.dport == c.sport && !s.payload.is_empty())
        .map(|s| s.payload.len())
        .collect();
    assert!(!flight.is_empty() && flight.len() <= 4, "{flight:?}");
    assert!(flight.iter().all(|&n| n <= MSS));

    tls.writer()
        .write_all(
            b"POST /readings HTTP/1.1\r\nHost: api.orbe.test\r\nContent-Length: 13\r\n\r\n{\"temp\":25.0}",
        )
        .unwrap();
    pump(&mut b, &mut c, &mut tls).unwrap();
    let reply = read_all(&mut tls);
    assert!(reply.starts_with("HTTP/1.1 201 Created\r\n"), "{reply}");
    assert!(reply.ends_with("\r\n\r\nok"), "{reply}");

    tls.writer()
        .write_all(b"GET /big HTTP/1.1\r\nHost: api.orbe.test\r\n\r\n")
        .unwrap();
    pump(&mut b, &mut c, &mut tls).unwrap();
    let reply = read_all(&mut tls);
    assert!(reply.ends_with(&"b".repeat(20_000)), "{}", reply.len());

    tls.send_close_notify();
    pump(&mut b, &mut c, &mut tls).unwrap();
    assert!(tls.process_new_packets().unwrap().peer_has_closed());
    assert!(c.srv_fin);
    c.send_flags(&mut b, TCP_FIN | TCP_ACK, &[]);
    c.advance(&mut b, 10);
    b
}

#[test]
fn rustls_gets_https_answers_through_the_air_and_both_sides_close() {
    let b = https_run();
    let https: Vec<_> = b
        .net
        .http_requests()
        .iter()
        .map(|r| (r.scheme, r.method.as_str(), r.path.as_str(), r.status))
        .collect();
    assert_eq!(
        https,
        [
            (HttpScheme::Https, "POST", "/readings", 201),
            (HttpScheme::Https, "GET", "/big", 200),
        ]
    );
    assert_eq!(b.net.http_requests()[0].body_text(), r#"{"temp":25.0}"#);
    let rows = b.rows();
    assert!(
        rows.iter().any(|r| r.contains(
            r#""event":"http","sta":"00:0d:93:82:36:3a","scheme":"https","method":"POST","host":"api.orbe.test","path":"/readings","status":201"#
        )),
        "{rows:#?}"
    );
    // close_notify makes no row.
    assert!(!rows.iter().any(|r| r.contains("tls_alert")), "{rows:#?}");
    assert!(
        !rows
            .iter()
            .any(|r| r.contains("\"lost\"") || r.contains("\"dropped\"")),
        "{rows:#?}"
    );
}

#[test]
fn a_large_answer_keeps_at_most_four_segments_in_flight() {
    let mut b = Bench::new(config());
    let mut c = Conn::open(&mut b, 50_010, HTTPS_PORT, 30);
    let mut tls = rustls_client("api.orbe.test", TEST_CA_DER);
    pump(&mut b, &mut c, &mut tls).unwrap();
    tls.writer()
        .write_all(b"GET /big HTTP/1.1\r\nHost: api.orbe.test\r\n\r\n")
        .unwrap();
    let mut wire = Vec::new();
    while tls.wants_write() {
        tls.write_tls(&mut wire).unwrap();
    }
    c.ack = false;
    let before = b.sent_tcp().len();
    c.send(&mut b, &wire);
    c.advance(&mut b, 200);
    let burst: Vec<_> = b.sent_tcp()[before..]
        .iter()
        .filter(|s| s.dport == c.sport && !s.payload.is_empty())
        .map(|s| (s.seq, s.payload.len()))
        .collect();
    // Four MSS go out, and no more until the station ACKs.
    let first: Vec<_> = burst.iter().take(4).collect();
    assert!(first.iter().all(|&&(_, n)| n == MSS), "{burst:?}");
    let unique: std::collections::BTreeSet<_> = burst.iter().map(|s| s.0).collect();
    assert_eq!(unique.len(), 4, "{burst:?}");
}

#[test]
fn a_client_alert_makes_a_tls_alert_row_and_the_server_closes() {
    let mut b = Bench::new(config());
    let mut c = Conn::open(&mut b, 50_020, HTTPS_PORT, 30);
    // A root that never signed the server's leaf.
    let mut tls = rustls_client("api.orbe.test", &leaf_cert_der("other.orbe.test"));
    assert!(pump(&mut b, &mut c, &mut tls).is_err());
    c.advance(&mut b, 10);
    assert!(c.srv_fin);
    let rows = b.rows();
    let alert: Vec<_> = rows.iter().filter(|r| r.contains("tls_alert")).collect();
    assert_eq!(alert.len(), 1, "{rows:#?}");
    let t = alert[0].split(',').next().unwrap();
    let want = |name: &str| {
        format!(
            r#"{t},"event":"tls_alert","sta":"00:0d:93:82:36:3a","host":"api.orbe.test","by":"station","level":"fatal","alert":"{name}"}}"#
        )
    };
    assert!(
        *alert[0] == want("unknown_ca") || *alert[0] == want("bad_certificate"),
        "{}",
        alert[0]
    );
    assert!(b.net.http_requests().is_empty());
}

#[test]
fn a_tcp_close_without_close_notify_gets_close_notify_and_fin() {
    let mut b = Bench::new(config());
    let mut c = Conn::open(&mut b, 50_030, HTTPS_PORT, 30);
    let mut tls = rustls_client("api.orbe.test", TEST_CA_DER);
    pump(&mut b, &mut c, &mut tls).unwrap();
    // Half a request, then FIN.
    tls.writer()
        .write_all(b"POST /readings HTTP/1.1\r\nHost: api.orbe.test\r\n")
        .unwrap();
    let mut wire = Vec::new();
    while tls.wants_write() {
        tls.write_tls(&mut wire).unwrap();
    }
    c.send_flags(&mut b, TCP_PSH | TCP_FIN | TCP_ACK, &wire);
    c.advance(&mut b, 10);
    assert!(c.srv_fin);
    let mut rd = &c.rx[..];
    while !rd.is_empty() {
        tls.read_tls(&mut rd).unwrap();
    }
    let state = tls.process_new_packets().unwrap();
    assert!(state.peer_has_closed());
    // The cut request got a 400 first.
    assert!(read_all(&mut tls).starts_with("HTTP/1.1 400 Bad Request\r\n"));
}

#[test]
fn a_stalled_handshake_closes_after_its_timeout_with_no_alert() {
    let mut b = Bench::new(config());
    let mut c = Conn::open(&mut b, 50_040, HTTPS_PORT, 30);
    c.send(&mut b, &[22, 3, 1, 0, 200, 1]);
    c.advance(&mut b, HANDSHAKE_TIMEOUT_PS / 1_000_000_000 - 100);
    assert!(!c.srv_fin);
    c.advance(&mut b, 200);
    assert!(c.srv_fin && c.rx.is_empty());
    let fin = b
        .sent_tcp()
        .into_iter()
        .filter(|s| s.dport == c.sport && s.flags & TCP_FIN != 0)
        .count();
    assert_eq!(fin, 1);
    assert!(!b.rows().iter().any(|r| r.contains("tls_alert")));
}

/// An HTTP keep-alive deadline and an HTTPS handshake deadline at the same picosecond: HTTP's
/// fires first, and a run split at any limit is the same run.
#[test]
fn https_and_http_deadlines_at_one_picosecond_fire_in_a_fixed_order() {
    let run = |split: bool| {
        let mut b = Bench::new(config());
        let mut http = Conn::open(&mut b, 50_050, HTTP_PORT, 30);
        let asked = http.t_ms;
        http.send(
            &mut b,
            b"GET /config HTTP/1.1\r\nHost: plain.orbe.test\r\n\r\n",
        );
        assert!(http.rx.starts_with(b"HTTP/1.1 200 OK\r\n"));
        // Accepted so that its handshake deadline is the keep-alive one.
        let keep = KEEPALIVE_TIMEOUT_PS / 1_000_000_000;
        let handshake = HANDSHAKE_TIMEOUT_PS / 1_000_000_000;
        let accept_ms = asked + keep - handshake;
        let mut https = Conn::open(&mut b, 50_051, HTTPS_PORT, accept_ms - 4);
        let deadline = asked + keep;
        if split {
            for t in [deadline - 1, deadline, deadline + 1] {
                b.run(ms(t as f64));
            }
        }
        b.run(ms((deadline + 50) as f64));
        http.collect(&mut b);
        https.collect(&mut b);
        assert!(http.srv_fin && https.srv_fin);
        let fins: Vec<u16> = b
            .sent_tcp()
            .into_iter()
            .filter(|s| s.flags & TCP_FIN != 0)
            .map(|s| s.dport)
            .collect();
        assert_eq!(fins, [50_050, 50_051]);
        // Both go out on the air right after the one deadline.
        let ends: Vec<u64> = data_sent(&b.air)
            .into_iter()
            .filter(|f| {
                let msdu = &f.mpdu[24..];
                msdu.len() >= 28 && msdu[8 + 9] == 6 && lan::read_tcp(msdu).flags & TCP_FIN != 0
            })
            .map(|f| f.end.as_ps())
            .collect();
        let at = ms(deadline as f64).as_ps();
        assert!(
            ends.len() == 2 && ends.iter().all(|&e| e > at && e < at + ms(2.0).as_ps()),
            "{ends:?} after {at}"
        );
        b.air.seen
    };
    assert_eq!(run(false), run(true));
}

#[test]
fn a_clone_at_any_step_replays_the_same_air() {
    let straight = https_run();
    let steps = &straight.log;
    let replay = |from: &Bench, steps: &[Step]| {
        let mut b = from.clone();
        for s in steps {
            b.step(s);
        }
        b.air.seen
    };
    assert_eq!(replay(&Bench::empty(config()), steps), straight.air.seen);
    // Clone at every third step, mid-handshake and mid-record among them, and run the copy on.
    let mut original = Bench::empty(config());
    for (i, s) in steps.iter().enumerate() {
        if i % 3 == 0 {
            assert_eq!(
                replay(&original, &steps[i..]),
                straight.air.seen,
                "clone at step {i} of {}",
                steps.len()
            );
        }
        original.step(s);
    }
}

#[test]
fn the_event_carries_the_alert_fields() {
    let event = Event::TlsAlert {
        sta: STA,
        host: "api.orbe.test".into(),
        by: By::Ap,
        level: AlertLevel::Fatal,
        alert: orbe_net::TlsAlert::HANDSHAKE_FAILURE,
    };
    let row = orbe_net::Row {
        at: Time::from_ps(5),
        event,
    };
    assert_eq!(
        row.json(),
        r#"{"t_ps":5,"event":"tls_alert","sta":"00:0d:93:82:36:3a","host":"api.orbe.test","by":"ap","level":"fatal","alert":"handshake_failure"}"#
    );
    let row = orbe_net::Row {
        at: Time::from_ps(5),
        event: Event::TlsAlert {
            sta: STA,
            host: String::new(),
            by: By::Station,
            level: AlertLevel::Warning,
            alert: orbe_net::TlsAlert(200),
        },
    };
    assert!(
        row.json()
            .ends_with(r#""host":"","by":"station","level":"warning","alert":200}"#)
    );
}
