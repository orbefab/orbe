//! The TLS 1.2 server against rustls, an independent client, and against a scripted client that
//! frames its records and messages any way a test asks.

use std::sync::OnceLock;

use orbe_crypto::gcm;
use orbe_crypto::prf::tls12_prf_sha256;
use orbe_crypto::x25519;
use orbe_model::Sha256;

use super::ca::{LeafCerts, leaf_cert_der, leaf_public_key};
use super::server::*;
use crate::By;

const API: &str = "api.orbe.test";
const OTHER: &str = "other.orbe.test";

fn certs() -> &'static LeafCerts {
    static CERTS: OnceLock<LeafCerts> = OnceLock::new();
    CERTS.get_or_init(|| LeafCerts::new([API, OTHER]))
}

fn ctx() -> TlsCtx<'static> {
    TlsCtx {
        certs: certs(),
        default_host: Some(API),
    }
}

fn feed(server: &mut TlsServer, bytes: &[u8]) -> TlsOut {
    let mut out = TlsOut::default();
    server.feed(&ctx(), bytes, &mut out);
    out
}

/// The one fatal alert the server sent, with nothing else.
fn sent_fatal(out: &TlsOut) -> TlsAlert {
    assert!(out.close, "{out:?}");
    match out.alerts.as_slice() {
        [(By::Ap, AlertLevel::Fatal, alert)] => *alert,
        other => panic!("expected one fatal alert, got {other:?}"),
    }
}

fn record(kind: u8, version: u16, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend(version.to_be_bytes());
    out.extend((body.len() as u16).to_be_bytes());
    out.extend(body);
    out
}

fn message(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend(&(body.len() as u32).to_be_bytes()[1..]);
    out.extend(body);
    out
}

/// Each record in `bytes`: its type, its version and its body.
fn records(mut bytes: &[u8]) -> Vec<(u8, u16, Vec<u8>)> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        let len = usize::from(u16::from_be_bytes([bytes[3], bytes[4]]));
        out.push((
            bytes[0],
            u16::from_be_bytes([bytes[1], bytes[2]]),
            bytes[5..5 + len].to_vec(),
        ));
        bytes = &bytes[5 + len..];
    }
    out
}

fn ext(kind: u16, data: &[u8]) -> Vec<u8> {
    let mut out = kind.to_be_bytes().to_vec();
    out.extend((data.len() as u16).to_be_bytes());
    out.extend(data);
    out
}

fn u16_vec(values: &[u16]) -> Vec<u8> {
    let mut out = ((values.len() * 2) as u16).to_be_bytes().to_vec();
    for v in values {
        out.extend(v.to_be_bytes());
    }
    out
}

/// What a scripted ClientHello offers. The default is what Arduino-ESP32 3.3.12's mbedTLS
/// sends: its suites with the renegotiation SCSV, `server_name`, its groups, uncompressed
/// points, its signature algorithms, `encrypt_then_mac`, `extended_master_secret` and an empty
/// `session_ticket`.
#[derive(Clone)]
struct Hello {
    record_version: u16,
    version: u16,
    session_id: Vec<u8>,
    suites: Vec<u16>,
    compression: Vec<u8>,
    sni: Option<String>,
    groups: Option<Vec<u16>>,
    point_formats: Option<Vec<u8>>,
    sig_algs: Option<Vec<u16>>,
    ems: bool,
    renegotiation_info: Option<Vec<u8>>,
    mfl: Option<u8>,
    /// Extensions after the rest, as they are.
    extra: Vec<Vec<u8>>,
    /// No extensions block at all.
    bare: bool,
}

impl Default for Hello {
    fn default() -> Hello {
        Hello {
            record_version: 0x0303,
            version: 0x0303,
            session_id: Vec::new(),
            suites: vec![0xc02c, 0xc030, 0xc02b, 0xc02f, 0x009d, 0x009c, 0x00ff],
            compression: vec![0],
            sni: Some(API.into()),
            groups: Some(vec![0x001d, 0x0017, 0x0018, 0x0019]),
            point_formats: Some(vec![0]),
            sig_algs: Some(vec![0x0403, 0x0804, 0x0805, 0x0806, 0x0601, 0x0501, 0x0401]),
            ems: true,
            renegotiation_info: None,
            mfl: None,
            extra: vec![ext(0x0016, &[]), ext(0x0023, &[])],
            bare: false,
        }
    }
}

impl Hello {
    fn body(&self, random: &[u8; 32]) -> Vec<u8> {
        let mut b = self.version.to_be_bytes().to_vec();
        b.extend(random);
        b.push(self.session_id.len() as u8);
        b.extend(&self.session_id);
        b.extend(u16_vec(&self.suites));
        b.push(self.compression.len() as u8);
        b.extend(&self.compression);
        if self.bare {
            return b;
        }
        let mut e = Vec::new();
        if let Some(host) = &self.sni {
            let mut list = vec![0];
            list.extend((host.len() as u16).to_be_bytes());
            list.extend(host.as_bytes());
            let mut data = (list.len() as u16).to_be_bytes().to_vec();
            data.extend(list);
            e.extend(ext(0x0000, &data));
        }
        if let Some(code) = self.mfl {
            e.extend(ext(0x0001, &[code]));
        }
        if let Some(groups) = &self.groups {
            e.extend(ext(0x000a, &u16_vec(groups)));
        }
        if let Some(formats) = &self.point_formats {
            let mut data = vec![formats.len() as u8];
            data.extend(formats);
            e.extend(ext(0x000b, &data));
        }
        if let Some(algs) = &self.sig_algs {
            e.extend(ext(0x000d, &u16_vec(algs)));
        }
        if self.ems {
            e.extend(ext(0x0017, &[]));
        }
        if let Some(info) = &self.renegotiation_info {
            let mut data = vec![info.len() as u8];
            data.extend(info);
            e.extend(ext(0xff01, &data));
        }
        for x in &self.extra {
            e.extend(x);
        }
        b.extend((e.len() as u16).to_be_bytes());
        b.extend(e);
        b
    }
}

#[derive(Clone)]
struct Keys {
    key: [u8; 16],
    salt: [u8; 4],
    seq: u64,
}

impl Keys {
    fn nonce(&self, explicit: &[u8]) -> [u8; 12] {
        let mut n = [0; 12];
        n[..4].copy_from_slice(&self.salt);
        n[4..].copy_from_slice(explicit);
        n
    }

    fn aad(&self, kind: u8, len: usize) -> Vec<u8> {
        let mut aad = self.seq.to_be_bytes().to_vec();
        aad.push(kind);
        aad.extend([3, 3]);
        aad.extend((len as u16).to_be_bytes());
        aad
    }
}

/// What the server's first flight said.
#[derive(Debug, Default)]
struct Flight {
    /// ServerHello's extensions, in order.
    extensions: Vec<(u16, Vec<u8>)>,
    cert: Vec<u8>,
    /// The length of each record of the flight.
    record_lens: Vec<usize>,
}

/// A TLS 1.2 client with fixed random values, written from RFC 5246, 5288, 7627 and 8422.
struct Client {
    hello: Hello,
    random: [u8; 32],
    secret: [u8; 32],
    transcript: Sha256,
    server_random: [u8; 32],
    server_public: [u8; 32],
    ems: bool,
    master: [u8; 48],
    write: Option<Keys>,
    read: Option<Keys>,
}

impl Client {
    fn new(hello: Hello) -> Client {
        Client {
            hello,
            random: [0x11; 32],
            secret: [0x22; 32],
            transcript: Sha256::default(),
            server_random: [0; 32],
            server_public: [0; 32],
            ems: false,
            master: [0; 48],
            write: None,
            read: None,
        }
    }

    fn client_hello_message(&mut self) -> Vec<u8> {
        let m = message(1, &self.hello.body(&self.random));
        self.transcript.update(&m);
        m
    }

    fn client_hello(&mut self) -> Vec<u8> {
        let m = self.client_hello_message();
        record(HANDSHAKE, self.hello.record_version, &m)
    }

    /// Reads the server's ServerHello to ServerHelloDone, checking its signature with the leaf's
    /// public key.
    fn read_flight(&mut self, bytes: &[u8]) -> Flight {
        let mut flight = Flight::default();
        let mut hs = Vec::new();
        for (kind, version, body) in records(bytes) {
            assert_eq!((kind, version), (HANDSHAKE, 0x0303));
            flight.record_lens.push(body.len());
            hs.extend(body);
        }
        self.transcript.update(&hs);
        let mut msgs = Vec::new();
        let mut rest = &hs[..];
        while !rest.is_empty() {
            let len = usize::from(rest[1]) << 16 | usize::from(rest[2]) << 8 | usize::from(rest[3]);
            msgs.push((rest[0], rest[4..4 + len].to_vec()));
            rest = &rest[4 + len..];
        }
        let kinds: Vec<u8> = msgs.iter().map(|m| m.0).collect();
        assert_eq!(kinds, [2, 11, 12, 14]);
        let sh = &msgs[0].1;
        assert_eq!(sh[..2], [3, 3]);
        self.server_random.copy_from_slice(&sh[2..34]);
        assert_eq!(sh[34], 0, "no session ID");
        assert_eq!(sh[35..37], SUITE.to_be_bytes());
        assert_eq!(sh[37], 0);
        let ext_len = usize::from(u16::from_be_bytes([sh[38], sh[39]]));
        let mut e = &sh[40..40 + ext_len];
        assert_eq!(sh.len(), 40 + ext_len);
        while !e.is_empty() {
            let kind = u16::from_be_bytes([e[0], e[1]]);
            let len = usize::from(u16::from_be_bytes([e[2], e[3]]));
            flight.extensions.push((kind, e[4..4 + len].to_vec()));
            e = &e[4 + len..];
        }
        self.ems = flight.extensions.iter().any(|x| x.0 == 0x0017);
        let cert = &msgs[1].1;
        let list = usize::from(cert[0]) << 16 | usize::from(cert[1]) << 8 | usize::from(cert[2]);
        assert_eq!(list + 3, cert.len());
        let one = usize::from(cert[3]) << 16 | usize::from(cert[4]) << 8 | usize::from(cert[5]);
        assert_eq!(one + 6, cert.len(), "the leaf alone");
        flight.cert = cert[6..].to_vec();
        let ske = &msgs[2].1;
        assert_eq!(ske[..4], [3, 0x00, 0x1d, 32]);
        self.server_public.copy_from_slice(&ske[4..36]);
        assert_eq!(ske[36..38], RSA_PKCS1_SHA256.to_be_bytes());
        let sig_len = usize::from(u16::from_be_bytes([ske[38], ske[39]]));
        assert_eq!(ske.len(), 40 + sig_len);
        let mut signed = self.random.to_vec();
        signed.extend(self.server_random);
        signed.extend(&ske[..36]);
        assert!(leaf_public_key().verify_pkcs1v15_sha256(&signed, &ske[40..]));
        assert!(msgs[3].1.is_empty());
        flight
    }

    fn client_key_exchange_message(&mut self) -> Vec<u8> {
        let mut body = vec![32];
        body.extend(x25519::public_key(self.secret));
        let m = message(16, &body);
        self.transcript.update(&m);
        let premaster = x25519::diffie_hellman(self.secret, self.server_public).unwrap();
        if self.ems {
            let hash = self.transcript.finish();
            tls12_prf_sha256(
                &premaster,
                b"extended master secret",
                &hash,
                &mut self.master,
            );
        } else {
            let seed = [self.random, self.server_random].concat();
            tls12_prf_sha256(&premaster, b"master secret", &seed, &mut self.master);
        }
        let mut block = [0; 40];
        let seed = [self.server_random, self.random].concat();
        tls12_prf_sha256(&self.master, b"key expansion", &seed, &mut block);
        let keys = |k: &[u8], s: &[u8]| Keys {
            key: k.try_into().unwrap(),
            salt: s.try_into().unwrap(),
            seq: 0,
        };
        self.write = Some(keys(&block[..16], &block[32..36]));
        self.read = Some(keys(&block[16..32], &block[36..40]));
        m
    }

    fn finished_message(&mut self) -> Vec<u8> {
        let mut verify = [0; 12];
        let hash = self.transcript.finish();
        tls12_prf_sha256(&self.master, b"client finished", &hash, &mut verify);
        let m = message(20, &verify);
        self.transcript.update(&m);
        m
    }

    /// ClientKeyExchange, ChangeCipherSpec and Finished, each in its own record.
    fn second_flight(&mut self) -> Vec<u8> {
        let cke = self.client_key_exchange_message();
        let mut out = record(HANDSHAKE, 0x0303, &cke);
        out.extend(record(CHANGE_CIPHER_SPEC, 0x0303, &[1]));
        let fin = self.finished_message();
        out.extend(self.seal(HANDSHAKE, &fin));
        out
    }

    fn seal(&mut self, kind: u8, plain: &[u8]) -> Vec<u8> {
        let keys = self.write.as_mut().unwrap();
        let explicit = keys.seq.to_be_bytes();
        let sealed = gcm::seal(
            &keys.key,
            &keys.nonce(&explicit),
            &keys.aad(kind, plain.len()),
            plain,
        );
        keys.seq += 1;
        let mut body = explicit.to_vec();
        body.extend(sealed);
        record(kind, 0x0303, &body)
    }

    /// Opens one sealed record, checking that its explicit nonce is its sequence number.
    fn open(&mut self, kind: u8, body: &[u8]) -> Vec<u8> {
        let keys = self.read.as_mut().unwrap();
        assert_eq!(body[..8], keys.seq.to_be_bytes(), "explicit nonce");
        let plain = gcm::open(
            &keys.key,
            &keys.nonce(&body[..8]),
            &keys.aad(kind, body.len() - 24),
            &body[8..],
        )
        .expect("the server's record authenticates");
        keys.seq += 1;
        plain
    }

    /// Reads the server's ChangeCipherSpec and Finished.
    fn read_finished(&mut self, bytes: &[u8]) {
        let recs = records(bytes);
        assert_eq!(recs.len(), 2, "{recs:?}");
        assert_eq!(recs[0], (CHANGE_CIPHER_SPEC, 0x0303, vec![1]));
        assert_eq!(recs[1].0, HANDSHAKE);
        let fin = self.open(HANDSHAKE, &recs[1].2);
        let mut verify = [0; 12];
        let hash = self.transcript.finish();
        tls12_prf_sha256(&self.master, b"server finished", &hash, &mut verify);
        assert_eq!(fin, message(20, &verify));
        self.transcript.update(&fin);
    }

    /// Opens every application record in `bytes`.
    fn open_all(&mut self, bytes: &[u8]) -> Vec<(u8, Vec<u8>)> {
        records(bytes)
            .into_iter()
            .map(|(kind, _, body)| (kind, self.open(kind, &body)))
            .collect()
    }
}

/// A client and a server through the handshake, with the client's records whole.
fn handshake(hello: Hello) -> (Client, TlsServer, Flight) {
    let mut client = Client::new(hello);
    let mut server = TlsServer::new(0);
    let out = feed(&mut server, &client.client_hello());
    assert!(out.alerts.is_empty(), "{out:?}");
    let flight = client.read_flight(&out.bytes);
    let out = feed(&mut server, &client.second_flight());
    assert!(out.alerts.is_empty(), "{out:?}");
    client.read_finished(&out.bytes);
    assert!(server.is_open());
    (client, server, flight)
}

#[test]
fn an_mbedtls_shaped_hello_gets_the_suite_ems_renegotiation_info_and_the_named_leaf() {
    let (mut client, mut server, flight) = handshake(Hello::default());
    assert_eq!(flight.cert, leaf_cert_der(API));
    // server_name used, then the point formats, EMS and the renegotiation answer. No
    // encrypt_then_mac and no session_ticket.
    let kinds: Vec<u16> = flight.extensions.iter().map(|e| e.0).collect();
    assert_eq!(kinds, [0x0000, 0x000b, 0x0017, 0xff01]);
    assert_eq!(flight.extensions[0].1, b"");
    assert_eq!(flight.extensions[1].1, [1, 0]);
    assert_eq!(flight.extensions[3].1, [0]);
    // The whole flight goes in one record.
    assert_eq!(flight.record_lens.len(), 1);

    // Application data each way, its sequence numbers counting from the Finished.
    let out = feed(
        &mut server,
        &client.seal(APPLICATION_DATA, b"GET / HTTP/1.1\r\n"),
    );
    assert_eq!(out.app, b"GET / HTTP/1.1\r\n");
    let out = feed(&mut server, &client.seal(APPLICATION_DATA, b"\r\n"));
    assert_eq!(out.app, b"\r\n");
    let mut bytes = Vec::new();
    server.send_app(b"one", &mut bytes);
    server.send_app(b"two", &mut bytes);
    assert_eq!(
        client.open_all(&bytes),
        [
            (APPLICATION_DATA, b"one".to_vec()),
            (APPLICATION_DATA, b"two".to_vec())
        ]
    );
    // Empty application data is allowed.
    let out = feed(&mut server, &client.seal(APPLICATION_DATA, b""));
    assert!(out.app.is_empty() && out.alerts.is_empty() && !out.close);

    // close_notify each way, which makes no fatal alert.
    let out = feed(&mut server, &client.seal(ALERT, &[1, 0]));
    assert!(out.peer_closed && !out.close);
    // Nothing after it is read.
    let after = feed(&mut server, &client.seal(APPLICATION_DATA, b"late"));
    assert_eq!(after, TlsOut::default());
    let mut out = TlsOut::default();
    server.close_notify(&mut out);
    server.close_notify(&mut out);
    assert_eq!(client.open_all(&out.bytes), [(ALERT, vec![1, 0])]);
    assert!(server.is_closed());
}

#[test]
fn ems_is_used_only_when_offered_and_both_master_secrets_finish() {
    let (_, _, flight) = handshake(Hello {
        ems: false,
        ..Hello::default()
    });
    assert!(!flight.extensions.iter().any(|e| e.0 == 0x0017));
    let (client, _, _) = handshake(Hello::default());
    assert!(client.ems);
}

#[test]
fn sni_picks_the_leaf_and_an_unknown_or_missing_name_gets_the_default_leaf() {
    let (_, _, flight) = handshake(Hello {
        sni: Some("Other.Orbe.Test".into()),
        ..Hello::default()
    });
    assert_eq!(flight.cert, leaf_cert_der(OTHER));
    assert_eq!(flight.extensions[0], (0x0000, Vec::new()));
    for sni in [Some("plain.orbe.test".to_string()), None] {
        let (_, server, flight) = handshake(Hello {
            sni: sni.clone(),
            ..Hello::default()
        });
        assert_eq!(flight.cert, leaf_cert_der(API));
        assert!(!flight.extensions.iter().any(|e| e.0 == 0x0000));
        assert_eq!(server.sni(), sni.as_deref());
    }
}

#[test]
fn renegotiation_info_is_answered_and_renegotiation_refused() {
    // The empty extension without the SCSV.
    let (mut client, mut server, flight) = handshake(Hello {
        suites: vec![SUITE],
        renegotiation_info: Some(Vec::new()),
        ..Hello::default()
    });
    assert_eq!(flight.extensions.last().unwrap(), &(0xff01, vec![0]));
    // Neither: no answer.
    let (_, _, plain) = handshake(Hello {
        suites: vec![SUITE],
        ..Hello::default()
    });
    assert!(!plain.extensions.iter().any(|e| e.0 == 0xff01));
    // A non-empty one on a first handshake.
    let mut c = Client::new(Hello {
        renegotiation_info: Some(vec![1; 12]),
        ..Hello::default()
    });
    let out = feed(&mut TlsServer::new(0), &c.client_hello());
    assert_eq!(sent_fatal(&out), TlsAlert::HANDSHAKE_FAILURE);

    // A ClientHello on the open connection gets a no_renegotiation warning, and the
    // connection goes on.
    let again = message(1, &Hello::default().body(&[0x33; 32]));
    let out = feed(&mut server, &client.seal(HANDSHAKE, &again));
    assert_eq!(
        out.alerts,
        [(By::Ap, AlertLevel::Warning, TlsAlert::NO_RENEGOTIATION)]
    );
    assert!(!out.close);
    assert_eq!(client.open_all(&out.bytes), [(ALERT, vec![1, 100])]);
    let out = feed(&mut server, &client.seal(APPLICATION_DATA, b"still"));
    assert_eq!(out.app, b"still");
}

#[test]
fn what_it_cannot_agree_on_gets_handshake_failure() {
    let cases = [
        Hello {
            suites: vec![0xc030, 0x009c],
            ..Hello::default()
        },
        Hello {
            groups: Some(vec![0x0017, 0x0018]),
            ..Hello::default()
        },
        Hello {
            groups: None,
            ..Hello::default()
        },
        Hello {
            sig_algs: Some(vec![0x0403, 0x0804, 0x0501, 0x0601]),
            ..Hello::default()
        },
        Hello {
            sig_algs: None,
            ..Hello::default()
        },
        Hello {
            bare: true,
            ..Hello::default()
        },
    ];
    for hello in cases {
        let mut c = Client::new(hello);
        let mut server = TlsServer::new(0);
        let out = feed(&mut server, &c.client_hello());
        assert_eq!(sent_fatal(&out), TlsAlert::HANDSHAKE_FAILURE);
        // A plaintext alert, and nothing more is read.
        assert_eq!(records(&out.bytes), [(ALERT, 0x0303, vec![2, 40])]);
        assert_eq!(feed(&mut server, &c.client_hello()), TlsOut::default());
    }
}

#[test]
fn bad_hellos_get_protocol_version_illegal_parameter_or_decode_error() {
    let cases: Vec<(Hello, TlsAlert)> = vec![
        (
            Hello {
                version: 0x0302,
                ..Hello::default()
            },
            TlsAlert::PROTOCOL_VERSION,
        ),
        (
            Hello {
                compression: vec![1],
                ..Hello::default()
            },
            TlsAlert::ILLEGAL_PARAMETER,
        ),
        (
            Hello {
                point_formats: Some(vec![1, 2]),
                ..Hello::default()
            },
            TlsAlert::ILLEGAL_PARAMETER,
        ),
        (
            Hello {
                mfl: Some(5),
                ..Hello::default()
            },
            TlsAlert::ILLEGAL_PARAMETER,
        ),
        (
            Hello {
                extra: vec![ext(0x0017, &[])],
                ..Hello::default()
            },
            TlsAlert::ILLEGAL_PARAMETER,
        ),
        (
            Hello {
                extra: vec![ext(0x0017, &[0])],
                ems: false,
                ..Hello::default()
            },
            TlsAlert::DECODE_ERROR,
        ),
        (
            Hello {
                session_id: vec![0; 33],
                ..Hello::default()
            },
            TlsAlert::DECODE_ERROR,
        ),
        (
            Hello {
                suites: Vec::new(),
                ..Hello::default()
            },
            TlsAlert::DECODE_ERROR,
        ),
    ];
    for (hello, want) in cases {
        let mut c = Client::new(hello);
        let out = feed(&mut TlsServer::new(0), &c.client_hello());
        assert_eq!(sent_fatal(&out), want);
    }
    // Every cut of a good ClientHello body is a decode_error, never a panic.
    let body = Hello::default().body(&[0x11; 32]);
    for len in 0..body.len() {
        let rec = record(HANDSHAKE, 0x0303, &message(1, &body[..len]));
        let out = feed(&mut TlsServer::new(0), &rec);
        if len == 0 {
            assert_eq!(sent_fatal(&out), TlsAlert::DECODE_ERROR);
        } else {
            assert!(out.close, "cut at {len}: {out:?}");
        }
    }
    // An unknown extension is ignored, and a newer client version agrees on TLS 1.2.
    handshake(Hello {
        version: 0x0304,
        record_version: 0x0301,
        extra: vec![ext(0x1234, b"whatever"), ext(0x0016, &[])],
        ..Hello::default()
    });
}

#[test]
fn record_versions_follow_rfc_5246_appendix_e() {
    // Any {3, x} before the ServerHello.
    for v in [0x0300, 0x0301, 0x0302, 0x0303] {
        let mut c = Client::new(Hello {
            record_version: v,
            ..Hello::default()
        });
        let out = feed(&mut TlsServer::new(0), &c.client_hello());
        assert!(out.alerts.is_empty(), "{v:04x}");
    }
    let mut c = Client::new(Hello {
        record_version: 0x0203,
        ..Hello::default()
    });
    let out = feed(&mut TlsServer::new(0), &c.client_hello());
    assert_eq!(sent_fatal(&out), TlsAlert::PROTOCOL_VERSION);
    // An SSL 2.0 hello's first byte is no record type.
    let out = feed(&mut TlsServer::new(0), &[0x80, 0x2e, 0x01, 0x03, 0x01]);
    assert_eq!(sent_fatal(&out), TlsAlert::UNEXPECTED_MESSAGE);
    // After it, only {3, 3}.
    let mut c = Client::new(Hello::default());
    let mut server = TlsServer::new(0);
    let out = feed(&mut server, &c.client_hello());
    c.read_flight(&out.bytes);
    let mut cke = record(HANDSHAKE, 0x0303, &c.client_key_exchange_message());
    cke[2] = 1;
    let out = feed(&mut server, &cke);
    assert_eq!(sent_fatal(&out), TlsAlert::PROTOCOL_VERSION);
}

#[test]
fn messages_out_of_order_get_unexpected_message() {
    let hello = Client::new(Hello::default()).client_hello_message();
    let mut c = Client::new(Hello::default());
    let mut server = TlsServer::new(0);
    let flight = feed(&mut server, &c.client_hello());
    c.read_flight(&flight.bytes);
    let cke = c.client_key_exchange_message();
    let fin_plain = message(20, &[0; 12]);

    let cases: Vec<(&str, Vec<Vec<u8>>)> = vec![
        ("key exchange first", vec![record(HANDSHAKE, 0x0303, &cke)]),
        (
            "application data first",
            vec![record(APPLICATION_DATA, 0x0303, b"GET")],
        ),
        (
            "change cipher spec first",
            vec![record(CHANGE_CIPHER_SPEC, 0x0303, &[1])],
        ),
        (
            "two hellos",
            vec![record(
                HANDSHAKE,
                0x0303,
                &[hello.clone(), hello.clone()].concat(),
            )],
        ),
        (
            "finished before change cipher spec",
            vec![
                record(HANDSHAKE, 0x0303, &hello),
                record(HANDSHAKE, 0x0303, &cke),
                record(HANDSHAKE, 0x0303, &fin_plain),
            ],
        ),
        (
            "a certificate it never asked for",
            vec![
                record(HANDSHAKE, 0x0303, &hello),
                record(HANDSHAKE, 0x0303, &message(11, &[0, 0, 0])),
            ],
        ),
        (
            "an empty handshake record",
            vec![record(HANDSHAKE, 0x0303, &[])],
        ),
        (
            "change cipher spec inside a cut message",
            vec![
                record(HANDSHAKE, 0x0303, &hello),
                record(HANDSHAKE, 0x0303, &cke[..10]),
                record(CHANGE_CIPHER_SPEC, 0x0303, &[1]),
            ],
        ),
        (
            "a record type it does not know",
            vec![record(24, 0x0303, b"hb")],
        ),
    ];
    for (name, recs) in cases {
        let mut server = TlsServer::new(0);
        let mut out = TlsOut::default();
        for rec in &recs {
            server.feed(&ctx(), rec, &mut out);
        }
        assert!(out.close, "{name}: {out:?}");
        assert_eq!(
            out.alerts.last(),
            Some(&(By::Ap, AlertLevel::Fatal, TlsAlert::UNEXPECTED_MESSAGE)),
            "{name}"
        );
    }
}

#[test]
fn a_bad_finished_is_decrypt_error_and_a_bad_tag_is_bad_record_mac() {
    // A Finished that authenticates but whose verify_data is wrong.
    let mut c = Client::new(Hello::default());
    let mut server = TlsServer::new(0);
    let out = feed(&mut server, &c.client_hello());
    c.read_flight(&out.bytes);
    let cke = c.client_key_exchange_message();
    let mut bytes = record(HANDSHAKE, 0x0303, &cke);
    bytes.extend(record(CHANGE_CIPHER_SPEC, 0x0303, &[1]));
    let mut fin = c.finished_message();
    fin[6] ^= 1;
    bytes.extend(c.seal(HANDSHAKE, &fin));
    let out = feed(&mut server, &bytes);
    assert_eq!(sent_fatal(&out), TlsAlert::DECRYPT_ERROR);
    // Its alert is in the clear, since the server never turned its keys on.
    assert_eq!(records(&out.bytes), [(ALERT, 0x0303, vec![2, 51])]);

    // A flipped bit in the sealed Finished.
    let mut c = Client::new(Hello::default());
    let mut server = TlsServer::new(0);
    let out = feed(&mut server, &c.client_hello());
    c.read_flight(&out.bytes);
    let mut bytes = c.second_flight();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x80;
    let out = feed(&mut server, &bytes);
    assert_eq!(sent_fatal(&out), TlsAlert::BAD_RECORD_MAC);

    // A record too short for its nonce and tag.
    let (mut c, mut server, _) = handshake(Hello::default());
    let out = feed(&mut server, &record(APPLICATION_DATA, 0x0303, &[0; 23]));
    assert_eq!(sent_fatal(&out), TlsAlert::BAD_RECORD_MAC);
    // On an open connection its alert is sealed.
    assert_eq!(c.open_all(&out.bytes), [(ALERT, vec![2, 20])]);

    // A flipped bit in application data, or a wrong sequence number.
    let (mut c, mut server, _) = handshake(Hello::default());
    let mut rec = c.seal(APPLICATION_DATA, b"hello");
    rec[5 + 8] ^= 1;
    assert_eq!(
        sent_fatal(&feed(&mut server, &rec)),
        TlsAlert::BAD_RECORD_MAC
    );
    let (mut c, mut server, _) = handshake(Hello::default());
    let _skipped = c.seal(APPLICATION_DATA, b"one");
    let rec = c.seal(APPLICATION_DATA, b"two");
    assert_eq!(
        sent_fatal(&feed(&mut server, &rec)),
        TlsAlert::BAD_RECORD_MAC
    );
}

#[test]
fn records_past_the_limit_get_record_overflow() {
    // 2^14 bytes of plaintext fit, and one more does not, in the clear and sealed.
    let mut over = record(HANDSHAKE, 0x0303, &[]);
    over[3..5].copy_from_slice(&((MAX_PLAINTEXT + 1) as u16).to_be_bytes());
    let out = feed(&mut TlsServer::new(0), &over);
    assert_eq!(sent_fatal(&out), TlsAlert::RECORD_OVERFLOW);

    let (mut c, mut server, _) = handshake(Hello::default());
    let full = vec![b'a'; MAX_PLAINTEXT];
    let out = feed(&mut server, &c.seal(APPLICATION_DATA, &full));
    assert_eq!(out.app.len(), MAX_PLAINTEXT);
    let rec = c.seal(APPLICATION_DATA, &[full, vec![b'b']].concat());
    let out = feed(&mut server, &rec[..5]);
    assert_eq!(sent_fatal(&out), TlsAlert::RECORD_OVERFLOW);
}

#[test]
fn max_fragment_length_is_honoured_both_ways() {
    let (mut c, mut server, flight) = handshake(Hello {
        mfl: Some(1),
        ..Hello::default()
    });
    assert!(flight.extensions.contains(&(0x0001, vec![1])));
    // The flight goes in records of at most 2^9 bytes.
    assert!(flight.record_lens.len() > 1);
    assert!(flight.record_lens.iter().all(|&n| n <= 512));
    let mut bytes = Vec::new();
    server.send_app(&[b'x'; 1300], &mut bytes);
    let opened = c.open_all(&bytes);
    let lens: Vec<usize> = opened.iter().map(|r| r.1.len()).collect();
    assert_eq!(lens, [512, 512, 276]);
    let out = feed(&mut server, &c.seal(APPLICATION_DATA, &[0; 512]));
    assert_eq!(out.app.len(), 512);
    let out = feed(&mut server, &c.seal(APPLICATION_DATA, &[0; 513]));
    assert_eq!(sent_fatal(&out), TlsAlert::RECORD_OVERFLOW);
}

#[test]
fn client_alerts_are_recorded_and_a_fatal_one_ends_the_connection_unanswered() {
    // unknown_ca in the clear, as mbedTLS sends when it does not trust the chain.
    let mut c = Client::new(Hello::default());
    let mut server = TlsServer::new(0);
    feed(&mut server, &c.client_hello());
    let out = feed(&mut server, &record(ALERT, 0x0303, &[2, 48]));
    assert_eq!(
        out.alerts,
        [(By::Station, AlertLevel::Fatal, TlsAlert::UNKNOWN_CA)]
    );
    assert!(out.close && out.bytes.is_empty());
    assert!(server.is_closed());

    // A warning goes on, and two alerts may share a record.
    let (mut c, mut server, _) = handshake(Hello::default());
    let out = feed(&mut server, &c.seal(ALERT, &[1, 90, 2, 42]));
    assert_eq!(
        out.alerts,
        [
            (By::Station, AlertLevel::Warning, TlsAlert::USER_CANCELED),
            (By::Station, AlertLevel::Fatal, TlsAlert::BAD_CERTIFICATE),
        ]
    );
    assert!(out.close && out.bytes.is_empty());

    // An odd-length alert, or a level that is neither.
    for (body, want) in [
        (vec![2, 48, 1], TlsAlert::DECODE_ERROR),
        (vec![3, 48], TlsAlert::ILLEGAL_PARAMETER),
    ] {
        let out = feed(&mut TlsServer::new(0), &record(ALERT, 0x0303, &body));
        assert_eq!(sent_fatal(&out), want);
    }
    // close_notify before the handshake ends closes too.
    let out = feed(&mut TlsServer::new(0), &record(ALERT, 0x0301, &[1, 0]));
    assert!(out.peer_closed && out.close);
}

#[test]
fn a_low_order_key_share_or_a_bad_length_is_refused() {
    for (body, want) in [
        (
            [vec![32], vec![0; 32]].concat(),
            TlsAlert::ILLEGAL_PARAMETER,
        ),
        ([vec![31], vec![9; 31]].concat(), TlsAlert::DECODE_ERROR),
        ([vec![32], vec![9; 33]].concat(), TlsAlert::DECODE_ERROR),
    ] {
        let mut c = Client::new(Hello::default());
        let mut server = TlsServer::new(0);
        let out = feed(&mut server, &c.client_hello());
        c.read_flight(&out.bytes);
        let out = feed(&mut server, &record(HANDSHAKE, 0x0303, &message(16, &body)));
        assert_eq!(sent_fatal(&out), want);
    }
}

/// The client's whole conversation as one byte string, and what the server sends back for it
/// fed whole: the flight, then the Finished, then two answers.
fn conversation(hello: Hello) -> (Vec<Vec<u8>>, Vec<u8>) {
    let mut c = Client::new(hello);
    let mut server = TlsServer::new(7);
    let mut sent = Vec::new();
    let mut back = Vec::new();
    let ch = c.client_hello();
    let out = feed(&mut server, &ch);
    sent.push(ch);
    c.read_flight(&out.bytes);
    back.extend(out.bytes);
    let second = c.second_flight();
    let out = feed(&mut server, &second);
    sent.push(second);
    back.extend(out.bytes);
    let app = [
        c.seal(APPLICATION_DATA, b"GET / HTTP/1.1\r\n"),
        c.seal(APPLICATION_DATA, b"Host: api.orbe.test\r\n\r\n"),
        c.seal(ALERT, &[1, 0]),
    ]
    .concat();
    sent.push(app);
    (sent, back)
}

/// Runs the server on `chunks` and collects what it sent and read.
fn run_chunks(chunks: &[&[u8]]) -> (Vec<u8>, Vec<u8>, bool) {
    let mut server = TlsServer::new(7);
    let mut sent = Vec::new();
    let mut app = Vec::new();
    let mut peer_closed = false;
    for chunk in chunks {
        let out = feed(&mut server, chunk);
        assert!(
            out.alerts
                .iter()
                .all(|a| *a == (By::Station, AlertLevel::Warning, TlsAlert::CLOSE_NOTIFY)),
            "{out:?}"
        );
        sent.extend(out.bytes);
        app.extend(out.app);
        peer_closed |= out.peer_closed;
    }
    (sent, app, peer_closed)
}

#[test]
fn a_stream_cut_at_every_byte_gives_the_same_bytes() {
    let (parts, back) = conversation(Hello::default());
    let all = parts.concat();
    let whole = run_chunks(&[&all]);
    assert_eq!(whole.0, back);
    assert_eq!(
        whole.1,
        b"GET / HTTP/1.1\r\nHost: api.orbe.test\r\n\r\n".to_vec()
    );
    assert!(whole.2);
    // One byte at a time.
    let bytes: Vec<&[u8]> = all.chunks(1).collect();
    assert_eq!(run_chunks(&bytes), whole);
    // Cut in two at every byte. Past the ClientHello, each run starts from a copy of a server
    // that has answered it, since each answer costs an RSA signature.
    let hello = parts[0].len();
    for k in 1..=hello {
        assert_eq!(run_chunks(&[&all[..k], &all[k..]]), whole, "cut at {k}");
    }
    let mut after_hello = TlsServer::new(7);
    let flight = feed(&mut after_hello, &all[..hello]);
    for k in hello + 1..all.len() {
        let mut server = after_hello.clone();
        let mut sent = flight.bytes.clone();
        let mut app = Vec::new();
        let mut peer_closed = false;
        for chunk in [&all[hello..k], &all[k..]] {
            let out = feed(&mut server, chunk);
            sent.extend(out.bytes);
            app.extend(out.app);
            peer_closed |= out.peer_closed;
        }
        assert_eq!((sent, app, peer_closed), whole, "cut at {k}");
    }
}

#[test]
fn handshake_messages_cut_across_records_or_sharing_one_are_read_alike() {
    let mut c = Client::new(Hello::default());
    let hello = c.client_hello_message();
    // The ClientHello in three records, its header cut too.
    let mut server = TlsServer::new(0);
    let mut cut = Vec::new();
    for part in [&hello[..2], &hello[2..40], &hello[40..]] {
        cut.extend(record(HANDSHAKE, 0x0303, part));
    }
    let a = feed(&mut server, &cut);
    let b = feed(&mut TlsServer::new(0), &record(HANDSHAKE, 0x0303, &hello));
    assert_eq!(a, b);
    c.read_flight(&a.bytes);
    // The ClientKeyExchange in one record per byte, then ChangeCipherSpec and Finished, all in
    // one segment.
    let cke = c.client_key_exchange_message();
    let mut bytes: Vec<u8> = cke
        .chunks(1)
        .flat_map(|b| record(HANDSHAKE, 0x0303, b))
        .collect();
    bytes.extend(record(CHANGE_CIPHER_SPEC, 0x0303, &[1]));
    let fin = c.finished_message();
    // The sealed Finished cut across two records.
    bytes.extend(c.seal(HANDSHAKE, &fin[..5]));
    bytes.extend(c.seal(HANDSHAKE, &fin[5..]));
    let out = feed(&mut server, &bytes);
    assert!(out.alerts.is_empty(), "{out:?}");
    c.read_finished(&out.bytes);
    // An alert may come between the parts of a cut message.
    let mut c = Client::new(Hello::default());
    let hello = c.client_hello_message();
    let mut server = TlsServer::new(0);
    let mut bytes = record(HANDSHAKE, 0x0303, &hello[..20]);
    bytes.extend(record(ALERT, 0x0303, &[1, 90]));
    bytes.extend(record(HANDSHAKE, 0x0303, &hello[20..]));
    let out = feed(&mut server, &bytes);
    assert_eq!(
        out.alerts,
        [(By::Station, AlertLevel::Warning, TlsAlert::USER_CANCELED)]
    );
    c.read_flight(&out.bytes);
}

#[test]
fn a_clone_mid_handshake_or_mid_record_replays_byte_for_byte() {
    let (parts, _) = conversation(Hello::default());
    let all = parts.concat();
    let whole = run_chunks(&[&all]);
    // Clone at every eighth cut, run the clone and the original on, and each matches.
    for k in (1..all.len()).step_by(8) {
        let mut server = TlsServer::new(7);
        let first = feed(&mut server, &all[..k]);
        let mut copy = server.clone();
        assert_eq!(copy, server);
        let a = feed(&mut server, &all[k..]);
        let b = feed(&mut copy, &all[k..]);
        assert_eq!(a, b, "cut at {k}");
        let sent = [first.bytes, a.bytes].concat();
        assert_eq!(sent, whole.0, "cut at {k}");
    }
    // Another connection number gives another server random and key share.
    let mut c = Client::new(Hello::default());
    let ch = c.client_hello();
    let a = feed(&mut TlsServer::new(7), &ch);
    let b = feed(&mut TlsServer::new(8), &ch);
    assert_ne!(a.bytes, b.bytes);
    assert_eq!(a.bytes, feed(&mut TlsServer::new(7), &ch).bytes);
}

#[test]
fn garbage_never_panics_the_server() {
    let (mut client, mut server, _) = handshake(Hello::default());
    let mut record = client.seal(APPLICATION_DATA, b"hello");
    record[5 + 8] ^= 1;
    assert_eq!(
        sent_fatal(&feed(&mut server, &record)),
        TlsAlert::BAD_RECORD_MAC
    );

    let (parts, _) = conversation(Hello::default());
    let all = parts.concat();
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    // Each ClientHello costs an RSA signature, so most runs start from a server that has
    // answered a good one.
    let mut after_hello = TlsServer::new(7);
    feed(&mut after_hello, &parts[0]);
    let rest = parts[1..].concat();
    for i in 0..3000 {
        let (mut server, mut bytes) = if i % 10 == 0 {
            (TlsServer::new(0), all.clone())
        } else {
            (after_hello.clone(), rest.clone())
        };
        for _ in 0..1 + next() % 4 {
            let k = (next() % bytes.len() as u64) as usize;
            bytes[k] ^= 1 << (next() % 8);
        }
        let cut = (next() % (bytes.len() as u64 + 1)) as usize;
        let _ = feed(&mut server, &bytes[..cut]);
        let _ = feed(&mut server, &bytes[cut..]);
    }
}

// rustls, an independent TLS 1.2 client, a dev-dependency on Linux only, where the tests run.
#[cfg(target_os = "linux")]
mod against_rustls {
    use std::sync::Arc;

    use rustls::pki_types::{CertificateDer, ServerName};

    use super::*;
    use crate::tls::ca::TEST_CA_DER;

    fn rustls_client(host: &str, root: &[u8]) -> rustls::ClientConnection {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from(root.to_vec())).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS12])
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.require_ems = true;
        let name = ServerName::try_from(host.to_string()).unwrap();
        rustls::ClientConnection::new(Arc::new(config), name).unwrap()
    }

    /// Moves bytes between the two until neither has more, the client's in pieces of at most
    /// `piece` bytes. Returns what the server took and sent.
    fn pump(
        client: &mut rustls::ClientConnection,
        server: &mut TlsServer,
        piece: usize,
    ) -> (TlsOut, Result<(), rustls::Error>) {
        let mut all = TlsOut::default();
        loop {
            let mut wire = Vec::new();
            while client.wants_write() {
                client.write_tls(&mut wire).unwrap();
            }
            let mut answer = Vec::new();
            for chunk in wire.chunks(piece.max(1)) {
                let out = feed(server, chunk);
                answer.extend(&out.bytes);
                all.app.extend(out.app);
                all.alerts.extend(out.alerts);
                all.peer_closed |= out.peer_closed;
                all.close |= out.close;
            }
            all.bytes.extend(&answer);
            if wire.is_empty() && answer.is_empty() {
                return (all, Ok(()));
            }
            let mut rd = &answer[..];
            while !rd.is_empty() {
                client.read_tls(&mut rd).unwrap();
                if let Err(e) = client.process_new_packets() {
                    // Let the client's alert reach the server.
                    let mut wire = Vec::new();
                    while client.wants_write() {
                        client.write_tls(&mut wire).unwrap();
                    }
                    let out = feed(server, &wire);
                    all.alerts.extend(out.alerts);
                    all.close |= out.close;
                    return (all, Err(e));
                }
            }
        }
    }

    #[test]
    fn rustls_completes_the_handshake_with_ems_and_exchanges_data_in_any_pieces() {
        for piece in [usize::MAX, 1, 7, 1436] {
            let mut client = rustls_client(API, TEST_CA_DER);
            let mut server = TlsServer::new(0);
            let (out, result) = pump(&mut client, &mut server, piece);
            result.unwrap();
            assert!(out.alerts.is_empty(), "{out:?}");
            assert!(!client.is_handshaking() && server.is_open());
            assert_eq!(
                client.negotiated_cipher_suite().unwrap().suite(),
                rustls::CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256
            );
            assert_eq!(
                client.negotiated_key_exchange_group().unwrap().name(),
                rustls::NamedGroup::X25519
            );

            use std::io::{Read, Write};
            client
                .writer()
                .write_all(b"GET /config HTTP/1.1\r\nHost: api.orbe.test\r\n\r\n")
                .unwrap();
            let (out, result) = pump(&mut client, &mut server, piece);
            result.unwrap();
            assert_eq!(
                out.app,
                b"GET /config HTTP/1.1\r\nHost: api.orbe.test\r\n\r\n"
            );

            // A reply larger than a record.
            let reply = vec![b'z'; MAX_PLAINTEXT + 100];
            let mut bytes = Vec::new();
            server.send_app(&reply, &mut bytes);
            let mut rd = &bytes[..];
            while !rd.is_empty() {
                client.read_tls(&mut rd).unwrap();
                client.process_new_packets().unwrap();
            }
            let mut got = Vec::new();
            let _ = client.reader().read_to_end(&mut got);
            assert_eq!(got, reply);

            // close_notify each way.
            client.send_close_notify();
            let (out, result) = pump(&mut client, &mut server, piece);
            result.unwrap();
            assert!(out.peer_closed);
            let mut back = TlsOut::default();
            server.close_notify(&mut back);
            client.read_tls(&mut &back.bytes[..]).unwrap();
            let state = client.process_new_packets().unwrap();
            assert!(state.peer_has_closed());
        }
    }

    #[test]
    fn rustls_refusing_the_chain_or_the_name_sends_an_alert_the_server_records() {
        // A root that did not sign the leaf.
        let mut client = rustls_client(API, &leaf_cert_der(OTHER));
        let mut server = TlsServer::new(0);
        let (out, result) = pump(&mut client, &mut server, usize::MAX);
        assert!(result.is_err());
        assert!(out.close);
        let [(By::Station, AlertLevel::Fatal, alert)] = out.alerts[..] else {
            panic!("{out:?}");
        };
        assert!(
            matches!(alert, TlsAlert::UNKNOWN_CA | TlsAlert::BAD_CERTIFICATE),
            "{alert:?}"
        );

        // A name the server has no leaf for gets the default leaf, which the client refuses.
        let mut client = rustls_client("plain.orbe.test", TEST_CA_DER);
        let mut server = TlsServer::new(0);
        let (out, result) = pump(&mut client, &mut server, usize::MAX);
        assert!(result.is_err());
        assert_eq!(server.sni(), Some("plain.orbe.test"));
        assert_eq!(
            out.alerts,
            [(By::Station, AlertLevel::Fatal, TlsAlert::BAD_CERTIFICATE)]
        );
    }
}
